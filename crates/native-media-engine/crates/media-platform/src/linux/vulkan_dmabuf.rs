use std::{
    collections::HashSet,
    ffi::CString,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

use ash::vk::Handle;
use ash::{Entry, vk};
use superiorteams_media_application::ports::gpu_video::NativeFrameImportPort;
use superiorteams_media_application::ports::gpu_video::NativeFrameProcessingPort;
use superiorteams_media_core::frame::{
    ColorPrimaries, ColorRange, Colorimetry, MatrixCoefficients, NativeFrameResource,
    NativeResourceKind, PixelFormat, TransferFunction, VideoFormat, VideoFrame, VideoFrameMetadata,
    VideoPlaneLayout,
};

use super::vulkan_video_processor::{
    LinuxVulkanCompositionMetrics, LinuxVulkanCompositionSubmission, LinuxVulkanCompositionTile,
    LinuxVulkanVideoProcessSubmission, LinuxVulkanVideoProcessorMetrics, MAX_COMPOSITION_TILES,
    composition_primaries_code, effective_nv12_colorimetry,
};
use super::{
    LinuxPipeWireNativeVideoFrame, LinuxPortalNativeVideoFrame, LinuxV4l2NativeVideoFrame,
    screencast::LinuxDmaBufPlaneDescriptor,
};

const DMA_BUF_YUYV_TO_NV12_SHADER: &str = r#"
struct Parameters {
    width: u32,
    height: u32,
    words_per_row: u32,
    format_kind: u32,
    source_offset_words: u32,
    _padding0: u32,
    _padding1: u32,
    _padding2: u32,
};

@group(0) @binding(0) var<storage, read> input_words: array<u32>;
@group(0) @binding(1) var<storage, read_write> output_words: array<u32>;
@group(0) @binding(2) var<uniform> parameters: Parameters;

fn channel(pixel: u32, shift: u32) -> u32 {
    return (pixel >> shift) & 0xffu;
}

fn bgra_luma(pixel: u32) -> u32 {
    let red = i32(channel(pixel, 16u));
    let green = i32(channel(pixel, 8u));
    let blue = i32(channel(pixel, 0u));
    return u32(clamp(16 + ((47 * red + 157 * green + 16 * blue + 128) >> 8), 16, 235));
}

fn bgra_chroma(pixel0: u32, pixel1: u32, pixel2: u32, pixel3: u32) -> vec2<u32> {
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

    let input_index = parameters.source_offset_words + row * parameters.words_per_row;
    if parameters.format_kind == 0u {
        let yuyv_index = input_index + group_x * 2u;
        let pair0 = input_words[yuyv_index];
        let pair1 = input_words[yuyv_index + 1u];
        let y0 = pair0 & 0xffu;
        let y1 = (pair0 >> 16u) & 0xffu;
        let y2 = pair1 & 0xffu;
        let y3 = (pair1 >> 16u) & 0xffu;
        let luma_index = row * groups_per_row + group_x;
        output_words[luma_index] = y0 | (y1 << 8u) | (y2 << 16u) | (y3 << 24u);

        if (row & 1u) == 0u {
            let next_index = yuyv_index + parameters.words_per_row;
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
        return;
    }

    let bgra_index = input_index + group_x * 4u;
    let pixel0 = input_words[bgra_index];
    let pixel1 = input_words[bgra_index + 1u];
    let pixel2 = input_words[bgra_index + 2u];
    let pixel3 = input_words[bgra_index + 3u];
    let luma_index = row * groups_per_row + group_x;
    output_words[luma_index] = bgra_luma(pixel0) | (bgra_luma(pixel1) << 8u) | (bgra_luma(pixel2) << 16u) | (bgra_luma(pixel3) << 24u);

    if (row & 1u) == 0u {
        let next_index = bgra_index + parameters.words_per_row;
        let next0 = input_words[next_index];
        let next1 = input_words[next_index + 1u];
        let next2 = input_words[next_index + 2u];
        let next3 = input_words[next_index + 3u];
        let uv0 = bgra_chroma(pixel0, pixel1, next0, next1);
        let uv1 = bgra_chroma(pixel2, pixel3, next2, next3);
        let chroma_base = parameters.width * parameters.height / 4u;
        let chroma_index = chroma_base + (row / 2u) * groups_per_row + group_x;
        output_words[chroma_index] = uv0.x | (uv0.y << 8u) | (uv1.x << 16u) | (uv1.y << 24u);
    }
}
"#;

/// Linux importer adapter for the existing hexagonal video import port.
#[derive(Clone, Default)]
pub struct LinuxVulkanDmaBufImporter {
    devices: Arc<OnceLock<Result<Vec<Arc<VulkanDmaBufDevice>>, String>>>,
    preferred_device_index: Arc<AtomicUsize>,
}

impl LinuxVulkanDmaBufImporter {
    /// Initializes candidate Vulkan devices before a live producer starts.
    /// This moves driver/queue startup latency out of the capture interval;
    /// actual format/modifier import is still checked for each frame.
    pub fn prepare(&self) -> Result<(), String> {
        self.devices
            .get_or_init(VulkanDmaBufDevice::open_all)
            .as_ref()
            .map(|_| ())
            .map_err(Clone::clone)
    }

    /// Makes an explicit CPU-backed copy of a Vulkan-produced NV12 frame.
    /// The normal processing submission stays GPU-resident; software codecs
    /// use this only at their CPU input boundary.
    pub fn readback_nv12_frame(&self, frame: &VideoFrame) -> Result<VideoFrame, String> {
        if frame.metadata().format.pixel_format != PixelFormat::Nv12 {
            return Err("VideoFrame is not an NV12 frame".into());
        }
        self.readback_video_frame(frame)
    }

    /// Makes an explicit CPU-backed copy of a Vulkan-produced video frame.
    /// This is a fallback boundary for consumers that cannot use its native
    /// DMA-BUF; the processing and composition submissions stay GPU-resident.
    pub fn readback_video_frame(&self, frame: &VideoFrame) -> Result<VideoFrame, String> {
        let resource = frame
            .native_resource()
            .ok_or_else(|| "VideoFrame is not a Vulkan DMA-BUF output".to_owned())?;
        let output = resource
            .as_any()
            .downcast_ref::<LinuxVulkanDmaBufVideoFrame>()
            .ok_or_else(|| "VideoFrame is not a Vulkan DMA-BUF output".to_owned())?;
        if frame.metadata().format.pixel_format != output.pixel_format {
            return Err("VideoFrame format does not match its Vulkan DMA-BUF resource".into());
        }
        let bytes = output.readback_video()?;
        VideoFrame::from_cpu(frame.metadata().clone(), Arc::from(bytes))
            .map_err(|error| format!("Vulkan video readback produced invalid frame: {error}"))
    }

    /// Uploads a CPU-mapped packed frame once, converts it with the same Ash
    /// compute path as an imported DMA-BUF, and keeps the NV12 result in an
    /// exported DMA-BUF when the selected device supports it.
    pub fn submit_cpu_packed_frame_processing(
        &self,
        frame: &VideoFrame,
    ) -> Result<LinuxVulkanVideoProcessSubmission, String> {
        let source_format = &frame.metadata().format;
        if !matches!(
            source_format.pixel_format,
            PixelFormat::Yuyv | PixelFormat::Bgra8
        ) {
            return Err(format!(
                "Vulkan host upload compute requires YUYV or BGRA, got {:?}",
                source_format.pixel_format
            ));
        }
        if source_format.planes.len() != 1 {
            return Err("Vulkan host upload compute requires one packed source plane".into());
        }
        let layout = &source_format.planes[0];
        let (plane, offset) =
            super::vulkan_video_processor::source_plane(frame, 0, layout.offset.unwrap_or(0))?;
        let native_resource = frame.native_resource();
        let portal_resource = native_resource.as_ref().and_then(|resource| {
            resource
                .as_any()
                .downcast_ref::<LinuxPortalNativeVideoFrame>()
        });
        let portal_host_allocation = portal_resource
            .and_then(|resource| resource.host_allocation(0).map(|host| (resource, host)));
        let input = PackedComputeSource::HostMapped {
            plane,
            offset,
            row_stride: layout.row_stride,
            portal_host_allocation,
        };
        let devices = self
            .devices
            .get_or_init(VulkanDmaBufDevice::open_all)
            .as_ref()
            .map_err(Clone::clone)?;
        let mut failures = Vec::new();
        for device in devices {
            match process_packed_frame_on_device(Arc::clone(device), frame, input.clone()) {
                Ok(submission) => return Ok(submission),
                Err(error) => failures.push(format!("{}: {error}", device.device_name)),
            }
        }
        Err(format!(
            "no Vulkan device could process the CPU-mapped packed frame: {}",
            failures.join("; ")
        ))
    }

    pub(super) fn compose_native_nv12(
        &self,
        width: u32,
        height: u32,
        tiles: &[LinuxVulkanCompositionTile],
        timestamp_skew_ns: u64,
    ) -> Result<LinuxVulkanCompositionSubmission, String> {
        let devices = self
            .devices
            .get_or_init(VulkanDmaBufDevice::open_all)
            .as_ref()
            .map_err(Clone::clone)?;
        let start_index = self.preferred_device_index.load(Ordering::Relaxed);
        let start_index = if start_index < devices.len() {
            start_index
        } else {
            0
        };
        let mut failures = Vec::new();
        for offset in 0..devices.len() {
            let index = (start_index + offset) % devices.len();
            match compose_native_nv12_on_device(
                Arc::clone(&devices[index]),
                width,
                height,
                tiles,
                timestamp_skew_ns,
            ) {
                Ok(submission) => {
                    self.preferred_device_index.store(index, Ordering::Relaxed);
                    return Ok(submission);
                }
                Err(error) => failures.push(format!("{}: {error}", devices[index].device_name)),
            }
        }
        Err(format!(
            "no Vulkan device could compose the native NV12 surfaces: {}",
            failures.join("; ")
        ))
    }
}

impl NativeFrameImportPort for LinuxVulkanDmaBufImporter {
    type ImportedFrame = LinuxVulkanDmaBufImage;
    type Error = String;

    fn import_native_frame(&self, frame: &VideoFrame) -> Result<Self::ImportedFrame, Self::Error> {
        let resource = frame
            .native_resource()
            .ok_or_else(|| "CPU-backed VideoFrame has no DMA-BUF to import".to_owned())?;
        let native = resource.as_any();
        let descriptors: Vec<_> =
            if let Some(resource) = native.downcast_ref::<LinuxV4l2NativeVideoFrame>() {
                (0..resource.plane_count())
                    .filter_map(|index| resource.dma_buf_plane(index))
                    .collect()
            } else if let Some(resource) = native.downcast_ref::<LinuxPortalNativeVideoFrame>() {
                (0..resource.plane_count())
                    .filter_map(|index| resource.dma_buf_plane(index))
                    .collect()
            } else if let Some(resource) = native.downcast_ref::<LinuxPipeWireNativeVideoFrame>() {
                (0..resource.plane_count())
                    .filter_map(|index| resource.dma_buf_plane(index))
                    .collect()
            } else {
                return Err(
                    "native VideoFrame resource is not a supported Linux DMA-BUF source".into(),
                );
            };
        if descriptors.len() != frame.metadata().format.planes.len() {
            return Err("native VideoFrame does not expose a DMA-BUF for every plane".into());
        }
        let devices = self
            .devices
            .get_or_init(VulkanDmaBufDevice::open_all)
            .as_ref()
            .map_err(Clone::clone)?;
        let start_index = self.preferred_device_index.load(Ordering::Relaxed);
        let start_index = if start_index < devices.len() {
            start_index
        } else {
            0
        };
        let mut failures = Vec::new();
        for offset in 0..devices.len() {
            let index = (start_index + offset) % devices.len();
            match LinuxVulkanDmaBufImage::import_planes_on_device(
                Arc::clone(&devices[index]),
                frame,
                &descriptors,
                frame.metadata().format.width,
                frame.metadata().format.height,
            ) {
                Ok(image) => {
                    self.preferred_device_index.store(index, Ordering::Relaxed);
                    return Ok(image);
                }
                Err(error) => failures.push(format!("{}: {error}", devices[index].device_name)),
            }
        }
        Err(format!(
            "all Vulkan devices refused DMA-BUF import: {}",
            failures.join("; ")
        ))
    }
}

impl NativeFrameProcessingPort for LinuxVulkanDmaBufImporter {
    type Submission = LinuxVulkanVideoProcessSubmission;
    type Error = String;

    fn submit_native_frame_processing(
        &self,
        frame: &VideoFrame,
    ) -> Result<Self::Submission, Self::Error> {
        let metadata = frame.metadata();
        if !matches!(
            metadata.format.pixel_format,
            PixelFormat::Yuyv | PixelFormat::Bgra8
        ) {
            return Err(format!(
                "Vulkan DMA-BUF compute currently requires YUYV or BGRA, got {:?}",
                metadata.format.pixel_format
            ));
        }
        if metadata.format.planes.len() != 1 {
            return Err("Vulkan DMA-BUF packed compute requires one source plane".into());
        }
        let resource = frame
            .native_resource()
            .ok_or_else(|| "CPU-backed VideoFrame has no DMA-BUF to import".to_owned())?;
        let source = if let Some(output) = resource
            .as_any()
            .downcast_ref::<LinuxVulkanDmaBufVideoFrame>()
        {
            if output.pixel_format != PixelFormat::Bgra8 {
                return Err(
                    "Vulkan DMA-BUF packed compute currently accepts Vulkan BGRA outputs".into(),
                );
            }
            PackedComputeSource::ExportedVulkan(Arc::clone(&output.buffer))
        } else {
            let descriptors = dma_buf_descriptors(frame)?;
            if descriptors.len() != 1 {
                return Err(
                    "Vulkan DMA-BUF packed compute requires one exported DMA-BUF plane".into(),
                );
            }
            PackedComputeSource::DmaBuf(descriptors[0])
        };
        let devices = self
            .devices
            .get_or_init(VulkanDmaBufDevice::open_all)
            .as_ref()
            .map_err(Clone::clone)?;
        let mut failures = Vec::new();
        for device in devices {
            match process_packed_frame_on_device(Arc::clone(device), frame, source.clone()) {
                Ok(submission) => {
                    return Ok(submission);
                }
                Err(error) => failures.push(format!("{}: {error}", device.device_name)),
            }
        }
        Err(format!(
            "no Vulkan device could process the packed DMA-BUF directly: {}",
            failures.join("; ")
        ))
    }
}

fn dma_buf_descriptors(frame: &VideoFrame) -> Result<Vec<LinuxDmaBufPlaneDescriptor<'_>>, String> {
    let native = frame
        .native_resource()
        .ok_or_else(|| "CPU-backed VideoFrame has no DMA-BUF to import".to_owned())?
        .as_any();
    let descriptors: Vec<_> = if let Some(resource) =
        native.downcast_ref::<LinuxV4l2NativeVideoFrame>()
    {
        (0..resource.plane_count())
            .filter_map(|index| resource.dma_buf_plane(index))
            .collect()
    } else if let Some(resource) = native.downcast_ref::<LinuxPortalNativeVideoFrame>() {
        (0..resource.plane_count())
            .filter_map(|index| resource.dma_buf_plane(index))
            .collect()
    } else if let Some(resource) = native.downcast_ref::<LinuxPipeWireNativeVideoFrame>() {
        (0..resource.plane_count())
            .filter_map(|index| resource.dma_buf_plane(index))
            .collect()
    } else {
        return Err("native VideoFrame resource is not a supported Linux DMA-BUF source".into());
    };
    if descriptors.len() != frame.metadata().format.planes.len() {
        return Err("native VideoFrame does not expose a DMA-BUF for every plane".into());
    }
    Ok(descriptors)
}

/// Imported Vulkan image that keeps the originating frame lease alive until
/// the image is destroyed. Vulkan format comes from the neutral frame format.
pub struct LinuxVulkanDmaBufImage {
    device: Arc<VulkanDmaBufDevice>,
    image: vk::Image,
    memories: Vec<vk::DeviceMemory>,
    source_frame: VideoFrame,
}

struct VulkanContext {
    _entry: Entry,
    instance: ash::Instance,
}

struct VulkanDmaBufDevice {
    context: Arc<VulkanContext>,
    physical_device: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    queue_submit_lock: Mutex<()>,
    processing_lock: Mutex<()>,
    queue_quarantined: AtomicBool,
    queue_family_index: u32,
    device_name: String,
    has_image_drm_format_modifier: bool,
    has_foreign_queue_family: bool,
    has_sync_fd_semaphore: bool,
    has_external_memory_host: bool,
    min_imported_host_pointer_alignment: vk::DeviceSize,
    compute_pipeline: Result<VulkanDmaBufComputePipeline, String>,
    native_composition_pipeline: Result<VulkanDmaBufComputePipeline, String>,
}

struct VulkanDmaBufComputePipeline {
    descriptor_set_layout: vk::DescriptorSetLayout,
    pipeline_layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

fn create_dmabuf_compute_pipeline(
    device: &ash::Device,
) -> Result<VulkanDmaBufComputePipeline, String> {
    let shader = naga::front::wgsl::parse_str(DMA_BUF_YUYV_TO_NV12_SHADER)
        .map_err(|error| format!("DMA-BUF compute WGSL parse failed: {error:?}"))?;
    let shader_info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&shader)
    .map_err(|error| format!("DMA-BUF compute WGSL validation failed: {error:?}"))?;
    let spirv = naga::back::spv::write_vec(
        &shader,
        &shader_info,
        &naga::back::spv::Options::default(),
        Some(&naga::back::spv::PipelineOptions {
            shader_stage: naga::ShaderStage::Compute,
            entry_point: "main".into(),
        }),
    )
    .map_err(|error| format!("DMA-BUF compute SPIR-V generation failed: {error:?}"))?;

    let bindings = [
        vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::COMPUTE),
        vk::DescriptorSetLayoutBinding::default()
            .binding(1)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::COMPUTE),
        vk::DescriptorSetLayoutBinding::default()
            .binding(2)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::COMPUTE),
    ];
    let descriptor_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
    let descriptor_set_layout =
        unsafe { device.create_descriptor_set_layout(&descriptor_info, None) }
            .map_err(|error| format!("DMA-BUF descriptor layout creation failed: {error:?}"))?;
    let set_layouts = [descriptor_set_layout];
    let pipeline_layout_info = vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts);
    let pipeline_layout =
        match unsafe { device.create_pipeline_layout(&pipeline_layout_info, None) } {
            Ok(layout) => layout,
            Err(error) => {
                unsafe { device.destroy_descriptor_set_layout(descriptor_set_layout, None) };
                return Err(format!(
                    "DMA-BUF pipeline layout creation failed: {error:?}"
                ));
            }
        };
    let shader_info = vk::ShaderModuleCreateInfo::default().code(&spirv);
    let shader_module = match unsafe { device.create_shader_module(&shader_info, None) } {
        Ok(shader) => shader,
        Err(error) => {
            unsafe {
                device.destroy_pipeline_layout(pipeline_layout, None);
                device.destroy_descriptor_set_layout(descriptor_set_layout, None);
            }
            return Err(format!("DMA-BUF shader module creation failed: {error:?}"));
        }
    };
    let entry = CString::new("main").expect("static Vulkan shader entry point");
    let stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(shader_module)
        .name(&entry);
    let create_info = vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(pipeline_layout);
    let pipeline = match unsafe {
        device.create_compute_pipelines(vk::PipelineCache::null(), &[create_info], None)
    } {
        Ok(pipelines) => pipelines[0],
        Err((pipelines, error)) => {
            unsafe {
                for pipeline in pipelines {
                    device.destroy_pipeline(pipeline, None);
                }
                device.destroy_shader_module(shader_module, None);
                device.destroy_pipeline_layout(pipeline_layout, None);
                device.destroy_descriptor_set_layout(descriptor_set_layout, None);
            }
            return Err(format!(
                "DMA-BUF compute pipeline creation failed: {error:?}"
            ));
        }
    };
    unsafe { device.destroy_shader_module(shader_module, None) };
    Ok(VulkanDmaBufComputePipeline {
        descriptor_set_layout,
        pipeline_layout,
        pipeline,
    })
}

fn native_composition_shader() -> Result<String, String> {
    let mut shader = super::vulkan_video_processor::NV12_COMPOSITION_SHADER.to_owned();
    let input_binding = "@group(0) @binding(0) var<storage, read> input_bytes: array<u32>;";
    if !shader.contains(input_binding) {
        return Err("NV12 composition shader no longer has its expected source binding".into());
    }
    let mut inputs = String::new();
    for index in 0..MAX_COMPOSITION_TILES {
        inputs.push_str(&format!(
            "@group(0) @binding({index}) var<storage, read> input_{index}: array<u32>;\n"
        ));
    }
    shader = shader.replace(input_binding, &inputs);
    shader = shader.replace(
        "@group(0) @binding(1) var<storage, read_write> output_pixels: array<u32>;",
        "@group(0) @binding(9) var<storage, read_write> output_pixels: array<u32>;",
    );
    shader = shader.replace(
        "@group(0) @binding(2) var<uniform> parameters: Parameters;",
        "@group(0) @binding(10) var<uniform> parameters: Parameters;",
    );
    let mut byte_loaders = String::new();
    for index in 0..MAX_COMPOSITION_TILES {
        byte_loaders.push_str(&format!(
            "fn load_byte_{index}(index: u32) -> u32 {{\n    let packed = input_{index}[index / 4u];\n    return (packed >> ((index & 3u) * 8u)) & 0xffu;\n}}\n\n"
        ));
    }
    let original_load_byte = "fn load_byte(index: u32) -> u32 {\n    let packed = input_bytes[index / 4u];\n    return (packed >> ((index & 3u) * 8u)) & 0xffu;\n}";
    if !shader.contains(original_load_byte) {
        return Err("NV12 composition shader no longer has its expected byte loader".into());
    }
    shader = shader.replace(original_load_byte, &byte_loaders);
    let selection_start = shader
        .find("    var selected_tile: i32 = -1;")
        .ok_or_else(|| "NV12 composition shader no longer has its tile selector".to_owned())?;
    let output_line = "    output_pixels[output_y * parameters.output_width + output_x] = pixel;\n";
    let selection_end = shader[selection_start..]
        .find(output_line)
        .map(|offset| selection_start + offset + output_line.len())
        .ok_or_else(|| "NV12 composition shader no longer has its output store".to_owned())?;
    let mut native_selection = String::new();
    for index in 0..MAX_COMPOSITION_TILES {
        native_selection.push_str(&format!(
            "    if parameters.tile_count > {index}u {{\n        let tile = parameters.tiles[{index}];\n        if output_x >= tile.destination_x && output_y >= tile.destination_y\n            && output_x < tile.destination_x + tile.destination_width\n            && output_y < tile.destination_y + tile.destination_height {{\n            let local_x = f32(output_x - tile.destination_x) + 0.5;\n            let local_y = f32(output_y - tile.destination_y) + 0.5;\n            let source_aspect = f32(tile.source_width) / f32(tile.source_height);\n            let destination_aspect = f32(tile.destination_width) / f32(tile.destination_height);\n            var fitted_width = f32(tile.destination_width);\n            var fitted_height = f32(tile.destination_height);\n            var offset_x = 0.0;\n            var offset_y = 0.0;\n            if source_aspect > destination_aspect {{\n                fitted_height = fitted_width / source_aspect;\n                offset_y = (f32(tile.destination_height) - fitted_height) * 0.5;\n            }} else {{\n                fitted_width = fitted_height * source_aspect;\n                offset_x = (f32(tile.destination_width) - fitted_width) * 0.5;\n            }}\n            if local_x >= offset_x && local_y >= offset_y\n                && local_x < offset_x + fitted_width\n                && local_y < offset_y + fitted_height {{\n                let source_x = min(u32((local_x - offset_x) * f32(tile.source_width) / fitted_width), tile.source_width - 1u);\n                let source_y = min(u32((local_y - offset_y) * f32(tile.source_height) / fitted_height), tile.source_height - 1u);\n                let y_index = tile.y_offset + source_y * tile.y_stride + source_x;\n                let uv_index = tile.uv_offset + (source_y / 2u) * tile.uv_stride + (source_x / 2u) * 2u;\n                let rgb = yuv_to_rgb(load_byte_{index}(y_index), load_byte_{index}(uv_index), load_byte_{index}(uv_index + 1u), tile);\n                let srgb = normalize_sdr_rgb(rgb, tile.transfer, tile.primaries);\n                let pixel = 0xff000000u | (srgb.x << 16u) | (srgb.y << 8u) | srgb.z;\n                output_pixels[output_y * parameters.output_width + output_x] = pixel;\n                return;\n            }}\n        }}\n    }}\n"
        ));
    }
    native_selection.push_str(
        "    output_pixels[output_y * parameters.output_width + output_x] = 0xff000000u;\n",
    );
    shader.replace_range(selection_start..selection_end, &native_selection);
    if shader.contains("input_bytes[") || shader.contains("load_byte(y_index)") {
        return Err("NV12 native composition shader source bindings were not rewritten".into());
    }
    Ok(shader)
}

fn create_native_composition_pipeline(
    device: &ash::Device,
) -> Result<VulkanDmaBufComputePipeline, String> {
    let shader_source = native_composition_shader()?;
    let shader = naga::front::wgsl::parse_str(&shader_source)
        .map_err(|error| format!("native composition WGSL parse failed: {error:?}"))?;
    let shader_info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&shader)
    .map_err(|error| format!("native composition WGSL validation failed: {error:?}"))?;
    let spirv = naga::back::spv::write_vec(
        &shader,
        &shader_info,
        &naga::back::spv::Options::default(),
        Some(&naga::back::spv::PipelineOptions {
            shader_stage: naga::ShaderStage::Compute,
            entry_point: "main".into(),
        }),
    )
    .map_err(|error| format!("native composition SPIR-V generation failed: {error:?}"))?;

    let mut bindings: Vec<_> = (0..(MAX_COMPOSITION_TILES as u32 + 1))
        .map(|binding| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        })
        .collect();
    bindings.push(
        vk::DescriptorSetLayoutBinding::default()
            .binding(MAX_COMPOSITION_TILES as u32 + 1)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::COMPUTE),
    );
    let descriptor_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
    let descriptor_set_layout =
        unsafe { device.create_descriptor_set_layout(&descriptor_info, None) }
            .map_err(|error| format!("native composition descriptor layout failed: {error:?}"))?;
    let set_layouts = [descriptor_set_layout];
    let pipeline_layout_info = vk::PipelineLayoutCreateInfo::default().set_layouts(&set_layouts);
    let pipeline_layout =
        match unsafe { device.create_pipeline_layout(&pipeline_layout_info, None) } {
            Ok(layout) => layout,
            Err(error) => {
                unsafe { device.destroy_descriptor_set_layout(descriptor_set_layout, None) };
                return Err(format!(
                    "native composition pipeline layout failed: {error:?}"
                ));
            }
        };
    let shader_module = match unsafe {
        device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&spirv), None)
    } {
        Ok(module) => module,
        Err(error) => {
            unsafe {
                device.destroy_pipeline_layout(pipeline_layout, None);
                device.destroy_descriptor_set_layout(descriptor_set_layout, None);
            }
            return Err(format!(
                "native composition shader module failed: {error:?}"
            ));
        }
    };
    let entry = CString::new("main").expect("static Vulkan shader entry point");
    let stage = vk::PipelineShaderStageCreateInfo::default()
        .stage(vk::ShaderStageFlags::COMPUTE)
        .module(shader_module)
        .name(&entry);
    let create_info = vk::ComputePipelineCreateInfo::default()
        .stage(stage)
        .layout(pipeline_layout);
    let pipeline = match unsafe {
        device.create_compute_pipelines(vk::PipelineCache::null(), &[create_info], None)
    } {
        Ok(pipelines) => pipelines[0],
        Err((pipelines, error)) => {
            unsafe {
                for pipeline in pipelines {
                    device.destroy_pipeline(pipeline, None);
                }
                device.destroy_shader_module(shader_module, None);
                device.destroy_pipeline_layout(pipeline_layout, None);
                device.destroy_descriptor_set_layout(descriptor_set_layout, None);
            }
            return Err(format!("native composition pipeline failed: {error:?}"));
        }
    };
    unsafe { device.destroy_shader_module(shader_module, None) };
    Ok(VulkanDmaBufComputePipeline {
        descriptor_set_layout,
        pipeline_layout,
        pipeline,
    })
}

impl VulkanDmaBufDevice {
    fn open_all() -> Result<Vec<Arc<Self>>, String> {
        let entry = unsafe { Entry::load() }
            .map_err(|error| format!("Vulkan loader unavailable: {error}"))?;
        let app_name = std::ffi::CString::new("SuperiorTeams DMA-BUF importer")
            .expect("static Vulkan application name");
        let app_info = vk::ApplicationInfo::default()
            .application_name(&app_name)
            .engine_name(&app_name)
            .api_version(vk::API_VERSION_1_1);
        let instance = unsafe {
            entry.create_instance(
                &vk::InstanceCreateInfo::default().application_info(&app_info),
                None,
            )
        }
        .map_err(|error| format!("Vulkan instance creation failed: {error:?}"))?;
        let context = Arc::new(VulkanContext {
            _entry: entry,
            instance,
        });
        let physical_devices = unsafe { context.instance.enumerate_physical_devices() }
            .map_err(|error| format!("Vulkan physical-device enumeration failed: {error:?}"))?;
        let mut devices = Vec::new();
        for physical_device in physical_devices {
            let properties = unsafe {
                context
                    .instance
                    .get_physical_device_properties(physical_device)
            };
            if matches!(
                properties.device_type,
                vk::PhysicalDeviceType::CPU | vk::PhysicalDeviceType::OTHER
            ) {
                continue;
            }
            let extensions = match unsafe {
                context
                    .instance
                    .enumerate_device_extension_properties(physical_device)
            } {
                Ok(extensions) => extensions,
                Err(_) => continue,
            };
            let extension_names: Vec<_> = extensions
                .iter()
                .map(|extension| unsafe {
                    std::ffi::CStr::from_ptr(extension.extension_name.as_ptr())
                })
                .collect();
            let required = [
                ash::khr::external_memory_fd::NAME,
                ash::ext::external_memory_dma_buf::NAME,
            ];
            if !required
                .iter()
                .all(|required| extension_names.contains(required))
            {
                continue;
            }
            let has_image_drm_format_modifier =
                extension_names.contains(&ash::ext::image_drm_format_modifier::NAME);
            let has_foreign_queue_family =
                extension_names.contains(&ash::ext::queue_family_foreign::NAME);
            let has_sync_fd_semaphore =
                extension_names.contains(&ash::khr::external_semaphore_fd::NAME);
            let mut min_imported_host_pointer_alignment = 0;
            let has_external_memory_host =
                if extension_names.contains(&ash::ext::external_memory_host::NAME) {
                    let mut host_properties =
                        vk::PhysicalDeviceExternalMemoryHostPropertiesEXT::default();
                    let mut properties2 =
                        vk::PhysicalDeviceProperties2::default().push_next(&mut host_properties);
                    unsafe {
                        context
                            .instance
                            .get_physical_device_properties2(physical_device, &mut properties2);
                    }
                    min_imported_host_pointer_alignment =
                        host_properties.min_imported_host_pointer_alignment;
                    let mut external_properties = vk::ExternalBufferProperties::default();
                    let external_info = vk::PhysicalDeviceExternalBufferInfo::default()
                        .usage(vk::BufferUsageFlags::STORAGE_BUFFER)
                        .handle_type(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT);
                    unsafe {
                        context
                            .instance
                            .get_physical_device_external_buffer_properties(
                                physical_device,
                                &external_info,
                                &mut external_properties,
                            );
                    }
                    min_imported_host_pointer_alignment > 0
                        && external_properties
                            .external_memory_properties
                            .external_memory_features
                            .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE)
                } else {
                    false
                };
            let queue_families = unsafe {
                context
                    .instance
                    .get_physical_device_queue_family_properties(physical_device)
            };
            let Some((queue_family_index, _)) =
                queue_families.iter().enumerate().find(|(_, family)| {
                    family.queue_count > 0 && family.queue_flags.contains(vk::QueueFlags::COMPUTE)
                })
            else {
                continue;
            };
            let Ok(queue_family_index) = u32::try_from(queue_family_index) else {
                continue;
            };
            let queue_priority = [1.0_f32];
            let queue_info = vk::DeviceQueueCreateInfo::default()
                .queue_family_index(queue_family_index)
                .queue_priorities(&queue_priority);
            let mut enabled_extensions = vec![
                ash::khr::external_memory_fd::NAME.as_ptr(),
                ash::ext::external_memory_dma_buf::NAME.as_ptr(),
            ];
            if has_image_drm_format_modifier {
                enabled_extensions.push(ash::ext::image_drm_format_modifier::NAME.as_ptr());
            }
            if has_foreign_queue_family {
                enabled_extensions.push(ash::ext::queue_family_foreign::NAME.as_ptr());
            }
            if has_sync_fd_semaphore {
                enabled_extensions.push(ash::khr::external_semaphore_fd::NAME.as_ptr());
            }
            if has_external_memory_host {
                enabled_extensions.push(ash::ext::external_memory_host::NAME.as_ptr());
            }
            let device = match unsafe {
                context.instance.create_device(
                    physical_device,
                    &vk::DeviceCreateInfo::default()
                        .queue_create_infos(std::slice::from_ref(&queue_info))
                        .enabled_extension_names(&enabled_extensions),
                    None,
                )
            } {
                Ok(device) => device,
                Err(_) => continue,
            };
            let queue = unsafe { device.get_device_queue(queue_family_index, 0) };
            let compute_pipeline = create_dmabuf_compute_pipeline(&device);
            let native_composition_pipeline = create_native_composition_pipeline(&device);
            let device_name = properties
                .device_name_as_c_str()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "unnamed Vulkan device".into());
            devices.push(Arc::new(Self {
                context: Arc::clone(&context),
                physical_device,
                device,
                queue,
                queue_submit_lock: Mutex::new(()),
                processing_lock: Mutex::new(()),
                queue_quarantined: AtomicBool::new(false),
                queue_family_index,
                device_name,
                has_image_drm_format_modifier,
                has_foreign_queue_family,
                has_sync_fd_semaphore,
                has_external_memory_host,
                min_imported_host_pointer_alignment,
                compute_pipeline,
                native_composition_pipeline,
            }));
        }
        if devices.is_empty() {
            Err("no hardware Vulkan device advertises DMA-BUF import extensions".into())
        } else {
            Ok(devices)
        }
    }
}

impl Drop for VulkanContext {
    fn drop(&mut self) {
        unsafe { self.instance.destroy_instance(None) };
    }
}

impl Drop for VulkanDmaBufDevice {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            if let Ok(pipeline) = &self.compute_pipeline {
                self.device.destroy_pipeline(pipeline.pipeline, None);
                self.device
                    .destroy_pipeline_layout(pipeline.pipeline_layout, None);
                self.device
                    .destroy_descriptor_set_layout(pipeline.descriptor_set_layout, None);
            }
            if let Ok(pipeline) = &self.native_composition_pipeline {
                self.device.destroy_pipeline(pipeline.pipeline, None);
                self.device
                    .destroy_pipeline_layout(pipeline.pipeline_layout, None);
                self.device
                    .destroy_descriptor_set_layout(pipeline.descriptor_set_layout, None);
            }
            self.device.destroy_device(None);
        }
    }
}

struct VulkanDmaBufBuffer {
    device: Arc<VulkanDmaBufDevice>,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    size: vk::DeviceSize,
    dmabuf_fd: Option<OwnedFd>,
}

impl Drop for VulkanDmaBufBuffer {
    fn drop(&mut self) {
        unsafe {
            self.device.device.destroy_buffer(self.buffer, None);
            self.device.device.free_memory(self.memory, None);
        }
    }
}

/// NV12 output owned by Vulkan and exported as a linear DMA-BUF. The frame
/// remains GPU-resident until a downstream adapter explicitly asks for CPU
/// bytes or imports the descriptor into a compatible hardware encoder.
pub struct LinuxVulkanDmaBufVideoFrame {
    buffer: Arc<VulkanDmaBufBuffer>,
    pixel_format: PixelFormat,
    width: u32,
    height: u32,
    visible_bytes: usize,
    device_identity: String,
}

impl LinuxVulkanDmaBufVideoFrame {
    pub(super) fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(super) fn dma_buf_fd(&self) -> Option<RawFd> {
        self.buffer.dmabuf_fd.as_ref().map(AsRawFd::as_raw_fd)
    }

    pub(super) fn readback_nv12(&self) -> Result<Vec<u8>, String> {
        if self.pixel_format != PixelFormat::Nv12 {
            return Err("Vulkan DMA-BUF resource is not NV12".into());
        }
        self.readback_video()
    }

    pub(super) fn readback_video(&self) -> Result<Vec<u8>, String> {
        readback_exported_video_buffer(&self.buffer, self.visible_bytes)
    }
}

impl NativeFrameResource for LinuxVulkanDmaBufVideoFrame {
    fn resource_kind(&self) -> NativeResourceKind {
        NativeResourceKind::GpuSurface
    }

    fn device_identity(&self) -> Option<&str> {
        Some(&self.device_identity)
    }

    fn debug_label(&self) -> &str {
        match self.pixel_format {
            PixelFormat::Nv12 => "Vulkan NV12 DMA-BUF",
            PixelFormat::Bgra8 => "Vulkan BGRA DMA-BUF",
            _ => "Vulkan DMA-BUF video frame",
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

struct VulkanDmaBufFrameResources {
    device: Arc<VulkanDmaBufDevice>,
    command_pool: vk::CommandPool,
    descriptor_pool: vk::DescriptorPool,
    fence: vk::Fence,
    input_sync_semaphore: vk::Semaphore,
}

impl Drop for VulkanDmaBufFrameResources {
    fn drop(&mut self) {
        unsafe {
            if self.fence != vk::Fence::null() {
                self.device.device.destroy_fence(self.fence, None);
            }
            if self.descriptor_pool != vk::DescriptorPool::null() {
                self.device
                    .device
                    .destroy_descriptor_pool(self.descriptor_pool, None);
            }
            if self.command_pool != vk::CommandPool::null() {
                self.device
                    .device
                    .destroy_command_pool(self.command_pool, None);
            }
            if self.input_sync_semaphore != vk::Semaphore::null() {
                self.device
                    .device
                    .destroy_semaphore(self.input_sync_semaphore, None);
            }
        }
    }
}

impl LinuxVulkanDmaBufImage {
    /// Import a single-plane DMA-BUF image on a hardware Vulkan device.
    pub fn import(
        source_frame: &VideoFrame,
        descriptor: LinuxDmaBufPlaneDescriptor<'_>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        Self::import_planes(source_frame, &[descriptor], width, height)
    }

    /// Import DRM modifier planes backed by one shared fd or distinct per-plane fds.
    /// Repeated imports should use [`LinuxVulkanDmaBufImporter`] so the Vulkan
    /// instance and logical device are retained across frames.
    pub fn import_planes(
        source_frame: &VideoFrame,
        descriptors: &[LinuxDmaBufPlaneDescriptor<'_>],
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        validate_import(source_frame, descriptors, width, height)?;
        let devices = VulkanDmaBufDevice::open_all()?;
        let mut failures = Vec::new();
        for device in devices {
            match Self::import_planes_on_device(
                Arc::clone(&device),
                source_frame,
                descriptors,
                width,
                height,
            ) {
                Ok(image) => return Ok(image),
                Err(error) => failures.push(format!("{}: {error}", device.device_name)),
            }
        }
        Err(format!(
            "all Vulkan devices refused DMA-BUF import: {}",
            failures.join("; ")
        ))
    }

    fn import_planes_on_device(
        device: Arc<VulkanDmaBufDevice>,
        source_frame: &VideoFrame,
        descriptors: &[LinuxDmaBufPlaneDescriptor<'_>],
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        if !device.has_image_drm_format_modifier {
            return Err(format!(
                "Vulkan device {} does not advertise VK_EXT_image_drm_format_modifier",
                device.device_name
            ));
        }
        let format = validate_import(source_frame, descriptors, width, height)?;
        let first = descriptors[0];
        let disjoint = descriptors
            .iter()
            .any(|descriptor| descriptor.fd() != first.fd());
        let physical_device = device.physical_device;
        let mut external_info = vk::PhysicalDeviceExternalImageFormatInfo::default()
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let mut modifier_info = vk::PhysicalDeviceImageDrmFormatModifierInfoEXT::default()
            .drm_format_modifier(first.modifier())
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let format_info = vk::PhysicalDeviceImageFormatInfo2::default()
            .format(format)
            .flags(if disjoint {
                vk::ImageCreateFlags::DISJOINT
            } else {
                vk::ImageCreateFlags::empty()
            })
            .ty(vk::ImageType::TYPE_2D)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(vk::ImageUsageFlags::SAMPLED)
            .push_next(&mut external_info)
            .push_next(&mut modifier_info);
        let mut external_properties = vk::ExternalImageFormatProperties::default();
        let mut image_properties =
            vk::ImageFormatProperties2::default().push_next(&mut external_properties);
        let import_properties_result = unsafe {
            device
                .context
                .instance
                .get_physical_device_image_format_properties2(
                    physical_device,
                    &format_info,
                    &mut image_properties,
                )
        };
        if let Err(error) = import_properties_result {
            return Err(format!(
                "Vulkan device {} rejected DMA-BUF format {format:?} with DRM modifier {:#018x}: {error:?}",
                device.device_name,
                first.modifier()
            ));
        }
        let external_features = external_properties
            .external_memory_properties
            .external_memory_features;
        if !external_features.contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE) {
            return Err(format!(
                "Vulkan device {} does not mark DMA-BUF format {format:?} with DRM modifier {:#018x} importable (external features: {external_features:?})",
                device.device_name,
                first.modifier()
            ));
        }
        let modifier_plane_count = drm_modifier_plane_count(
            &device.context.instance,
            physical_device,
            format,
            first.modifier(),
        )?;
        if modifier_plane_count as usize != descriptors.len() {
            return Err(format!(
                "DMA-BUF exposes {} planes but DRM modifier requires {modifier_plane_count} memory planes",
                descriptors.len()
            ));
        }
        let plane_layouts: Vec<_> = descriptors
            .iter()
            .map(|descriptor| vk::SubresourceLayout {
                offset: descriptor.offset() as u64,
                // Vulkan requires size=0 for explicit DRM modifier plane layouts.
                size: 0,
                row_pitch: descriptor.row_stride() as u64,
                array_pitch: 0,
                depth_pitch: 0,
            })
            .collect();
        let mut external_memory = vk::ExternalMemoryImageCreateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let mut explicit_modifier = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
            .drm_format_modifier(first.modifier())
            .plane_layouts(&plane_layouts);
        let image_info = vk::ImageCreateInfo::default()
            .flags(if disjoint {
                vk::ImageCreateFlags::DISJOINT
            } else {
                vk::ImageCreateFlags::empty()
            })
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(vk::ImageUsageFlags::SAMPLED)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut external_memory)
            .push_next(&mut explicit_modifier);
        let image = unsafe { device.device.create_image(&image_info, None) }
            .map_err(|error| format!("Vulkan DMA-BUF image creation failed: {error:?}"))?;
        let memory_properties = unsafe {
            device
                .context
                .instance
                .get_physical_device_memory_properties(physical_device)
        };
        let mut memories = Vec::with_capacity(if disjoint { descriptors.len() } else { 1 });
        if disjoint {
            for (index, descriptor) in descriptors.iter().enumerate() {
                let aspect = drm_memory_plane_aspect(index)?;
                let mut plane_info =
                    vk::ImagePlaneMemoryRequirementsInfo::default().plane_aspect(aspect);
                let requirements_info = vk::ImageMemoryRequirementsInfo2::default()
                    .image(image)
                    .push_next(&mut plane_info);
                let mut requirements = vk::MemoryRequirements2::default();
                unsafe {
                    device
                        .device
                        .get_image_memory_requirements2(&requirements_info, &mut requirements)
                };
                match import_dma_buf_memory(
                    &device,
                    image,
                    descriptor.fd(),
                    requirements.memory_requirements,
                    &memory_properties,
                ) {
                    Ok(memory) => memories.push(memory),
                    Err(error) => {
                        unsafe {
                            for memory in memories.drain(..) {
                                device.device.free_memory(memory, None);
                            }
                            device.device.destroy_image(image, None);
                        }
                        return Err(error);
                    }
                }
            }
        } else {
            let requirements = unsafe { device.device.get_image_memory_requirements(image) };
            match import_dma_buf_memory(
                &device,
                image,
                first.fd(),
                requirements,
                &memory_properties,
            ) {
                Ok(memory) => memories.push(memory),
                Err(error) => {
                    unsafe { device.device.destroy_image(image, None) };
                    return Err(error);
                }
            }
        }
        let bind_result = if disjoint {
            let mut plane_infos: Vec<_> = (0..memories.len())
                .map(|index| {
                    drm_memory_plane_aspect(index)
                        .map(|aspect| vk::BindImagePlaneMemoryInfo::default().plane_aspect(aspect))
                })
                .collect::<Result<_, _>>()?;
            let bind_infos: Vec<_> = memories
                .iter()
                .zip(plane_infos.iter_mut())
                .map(|(memory, plane_info)| {
                    vk::BindImageMemoryInfo::default()
                        .image(image)
                        .memory(*memory)
                        .memory_offset(0)
                        .push_next(plane_info)
                })
                .collect();
            unsafe { device.device.bind_image_memory2(&bind_infos) }
        } else {
            unsafe { device.device.bind_image_memory(image, memories[0], 0) }
        };
        if let Err(error) = bind_result {
            unsafe {
                for memory in memories {
                    device.device.free_memory(memory, None);
                }
                device.device.destroy_image(image, None);
            }
            return Err(format!("Vulkan image memory bind failed: {error:?}"));
        }
        Ok(Self {
            device,
            image,
            memories,
            source_frame: source_frame.clone(),
        })
    }

    pub fn image_handle(&self) -> u64 {
        use ash::vk::Handle;
        self.image.as_raw()
    }

    pub fn device_handle(&self) -> u64 {
        use ash::vk::Handle;
        self.device.device.handle().as_raw()
    }

    pub fn queue_handle(&self) -> u64 {
        use ash::vk::Handle;
        self.device.queue.as_raw()
    }

    pub fn device_name(&self) -> &str {
        &self.device.device_name
    }

    pub fn source_frame(&self) -> &VideoFrame {
        &self.source_frame
    }
}

impl Drop for LinuxVulkanDmaBufImage {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device.device_wait_idle();
            self.device.device.destroy_image(self.image, None);
            for memory in self.memories.drain(..) {
                self.device.device.free_memory(memory, None);
            }
        }
    }
}

fn validate_import(
    source_frame: &VideoFrame,
    descriptors: &[LinuxDmaBufPlaneDescriptor<'_>],
    width: u32,
    height: u32,
) -> Result<vk::Format, String> {
    if width == 0 || height == 0 {
        return Err("DMA-BUF Vulkan import requires non-zero dimensions".into());
    }
    let frame_format = &source_frame.metadata().format;
    if (frame_format.width, frame_format.height) != (width, height) {
        return Err("DMA-BUF import dimensions do not match the source frame".into());
    }
    let format = match frame_format.pixel_format {
        PixelFormat::Bgra8 => vk::Format::B8G8R8A8_UNORM,
        PixelFormat::Rgba8 => vk::Format::R8G8B8A8_UNORM,
        PixelFormat::Nv12 => vk::Format::G8_B8R8_2PLANE_420_UNORM,
        PixelFormat::P010 => vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16,
        PixelFormat::Yuyv => vk::Format::G8B8G8R8_422_UNORM,
        PixelFormat::Gray8 | PixelFormat::Rgba16Float => {
            return Err("Vulkan DMA-BUF import does not support this core pixel format".into());
        }
    };
    let Some(first) = descriptors.first() else {
        return Err("DMA-BUF Vulkan import requires at least one plane".into());
    };
    if descriptors.len() != frame_format.planes.len() {
        return Err("DMA-BUF plane count does not match the source VideoFrame".into());
    }
    if descriptors
        .iter()
        .zip(&frame_format.planes)
        .any(|(descriptor, layout)| {
            let Some(required_size) = layout.row_stride.checked_mul(layout.rows) else {
                return true;
            };
            descriptor.fd() < 0
                || descriptor.offset().checked_add(descriptor.size()).is_none()
                || descriptor.row_stride() == 0
                || descriptor.row_stride() != layout.row_stride
                || descriptor.size() < required_size
                || descriptor.modifier() != first.modifier()
        })
    {
        return Err("DMA-BUF plane descriptors do not match the source format/layout".into());
    }
    let distinct_fds: HashSet<_> = descriptors
        .iter()
        .map(|descriptor| descriptor.fd())
        .collect();
    if distinct_fds.len() > 1 && distinct_fds.len() != descriptors.len() {
        return Err(
            "DMA-BUF planes must use either one shared fd or one distinct fd per plane".into(),
        );
    }
    Ok(format)
}

fn drm_memory_plane_aspect(index: usize) -> Result<vk::ImageAspectFlags, String> {
    match index {
        0 => Ok(vk::ImageAspectFlags::MEMORY_PLANE_0_EXT),
        1 => Ok(vk::ImageAspectFlags::MEMORY_PLANE_1_EXT),
        2 => Ok(vk::ImageAspectFlags::MEMORY_PLANE_2_EXT),
        3 => Ok(vk::ImageAspectFlags::MEMORY_PLANE_3_EXT),
        _ => Err(format!(
            "Vulkan DRM memory plane index {index} is unsupported"
        )),
    }
}

fn drm_modifier_plane_count(
    instance: &ash::Instance,
    physical_device: vk::PhysicalDevice,
    format: vk::Format,
    modifier: u64,
) -> Result<u32, String> {
    let mut listed = vk::DrmFormatModifierPropertiesListEXT::default();
    let mut properties = vk::FormatProperties2::default().push_next(&mut listed);
    unsafe {
        instance.get_physical_device_format_properties2(physical_device, format, &mut properties)
    };
    let count = listed.drm_format_modifier_count as usize;
    let mut modifiers = vec![vk::DrmFormatModifierPropertiesEXT::default(); count];
    let mut listed = vk::DrmFormatModifierPropertiesListEXT::default()
        .drm_format_modifier_properties(&mut modifiers);
    let mut properties = vk::FormatProperties2::default().push_next(&mut listed);
    unsafe {
        instance.get_physical_device_format_properties2(physical_device, format, &mut properties)
    };
    modifiers
        .iter()
        .find(|properties| properties.drm_format_modifier == modifier)
        .map(|properties| properties.drm_format_modifier_plane_count)
        .ok_or_else(|| "Vulkan device does not expose the source DRM format modifier".into())
}

fn import_dma_buf_memory(
    device: &VulkanDmaBufDevice,
    image: vk::Image,
    fd: RawFd,
    requirements: vk::MemoryRequirements,
    memory_properties: &vk::PhysicalDeviceMemoryProperties,
) -> Result<vk::DeviceMemory, String> {
    let fd_loader =
        ash::khr::external_memory_fd::Device::new(&device.context.instance, &device.device);
    let mut fd_properties = vk::MemoryFdPropertiesKHR::default();
    // SAFETY: fd is borrowed from a retained frame lease and remains valid
    // through this query; only a duplicate is transferred to Vulkan.
    let fd_result = unsafe {
        (fd_loader.fp().get_memory_fd_properties_khr)(
            device.device.handle(),
            vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
            fd,
            &mut fd_properties,
        )
    };
    if fd_result != vk::Result::SUCCESS {
        return Err(format!(
            "Vulkan rejected DMA-BUF fd properties: {fd_result:?}"
        ));
    }
    let type_bits = requirements.memory_type_bits & fd_properties.memory_type_bits;
    let memory_type_index = (0..memory_properties.memory_type_count)
        .find(|index| type_bits & (1 << index) != 0)
        .ok_or_else(|| "no Vulkan memory type can bind this DMA-BUF plane".to_owned())?;
    let duplicate = duplicate_cloexec(fd)?;
    let duplicate_raw = duplicate.as_raw_fd();
    let mut import_info = vk::ImportMemoryFdInfoKHR::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
        .fd(duplicate_raw);
    let mut dedicated_info = vk::MemoryDedicatedAllocateInfo::default().image(image);
    let allocate_info = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type_index)
        .push_next(&mut import_info)
        .push_next(&mut dedicated_info);
    match unsafe { device.device.allocate_memory(&allocate_info, None) } {
        Ok(memory) => {
            // Vulkan owns duplicate_raw after successful import.
            std::mem::forget(duplicate);
            Ok(memory)
        }
        Err(error) => Err(format!("Vulkan DMA-BUF memory import failed: {error:?}")),
    }
}

fn duplicate_cloexec(fd: RawFd) -> Result<OwnedFd, String> {
    // SAFETY: fcntl duplicates this borrowed descriptor without changing its
    // ownership; Vulkan later consumes only the duplicate on successful import.
    let duplicate = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if duplicate < 0 {
        return Err(format!(
            "could not duplicate DMA-BUF fd: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(unsafe { OwnedFd::from_raw_fd(duplicate) })
}

fn create_owned_buffer(
    device: Arc<VulkanDmaBufDevice>,
    size: vk::DeviceSize,
    usage: vk::BufferUsageFlags,
    required_memory: vk::MemoryPropertyFlags,
    preferred_memory: vk::MemoryPropertyFlags,
) -> Result<VulkanDmaBufBuffer, String> {
    if size == 0 {
        return Err("Vulkan buffer size must be non-zero".into());
    }
    let buffer_info = vk::BufferCreateInfo::default()
        .size(size)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let buffer = unsafe { device.device.create_buffer(&buffer_info, None) }
        .map_err(|error| format!("Vulkan buffer creation failed: {error:?}"))?;
    let requirements = unsafe { device.device.get_buffer_memory_requirements(buffer) };
    let memory_properties = unsafe {
        device
            .context
            .instance
            .get_physical_device_memory_properties(device.physical_device)
    };
    let memory_type_index = select_memory_type(
        requirements.memory_type_bits,
        required_memory,
        preferred_memory,
        &memory_properties,
    )
    .ok_or_else(|| {
        unsafe { device.device.destroy_buffer(buffer, None) };
        format!("no Vulkan memory type satisfies {required_memory:?} for buffer")
    })?;
    let allocation_info = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type_index);
    let memory = match unsafe { device.device.allocate_memory(&allocation_info, None) } {
        Ok(memory) => memory,
        Err(error) => {
            unsafe { device.device.destroy_buffer(buffer, None) };
            return Err(format!("Vulkan buffer memory allocation failed: {error:?}"));
        }
    };
    if let Err(error) = unsafe { device.device.bind_buffer_memory(buffer, memory, 0) } {
        unsafe {
            device.device.free_memory(memory, None);
            device.device.destroy_buffer(buffer, None);
        }
        return Err(format!("Vulkan buffer memory bind failed: {error:?}"));
    }
    Ok(VulkanDmaBufBuffer {
        device,
        buffer,
        memory,
        size,
        dmabuf_fd: None,
    })
}

fn import_host_pointer_as_storage_buffer(
    device: Arc<VulkanDmaBufDevice>,
    host_pointer: usize,
    host_size: usize,
) -> Result<Arc<VulkanDmaBufBuffer>, String> {
    if !device.has_external_memory_host {
        return Err("Vulkan device does not support importable external host allocations".into());
    }
    let alignment = usize::try_from(device.min_imported_host_pointer_alignment)
        .map_err(|_| "Vulkan host-pointer alignment exceeds addressable size".to_owned())?;
    if alignment == 0
        || host_pointer == 0
        || !host_pointer.is_multiple_of(alignment)
        || host_size == 0
        || !host_size.is_multiple_of(alignment)
    {
        return Err(format!(
            "Portal host allocation is not import-aligned: pointer={host_pointer:#x}, size={host_size}, required_alignment={alignment}"
        ));
    }
    let handle_type = vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT;
    let loader =
        ash::ext::external_memory_host::Device::new(&device.context.instance, &device.device);
    let mut host_pointer_properties = vk::MemoryHostPointerPropertiesEXT::default();
    // SAFETY: the Portal mapping remains alive through the frame lease; the
    // extension was enabled on this logical device and the pointer is aligned.
    let query_result = unsafe {
        (loader.fp().get_memory_host_pointer_properties_ext)(
            device.device.handle(),
            handle_type,
            host_pointer as *const std::ffi::c_void,
            &mut host_pointer_properties,
        )
    };
    if query_result != vk::Result::SUCCESS {
        return Err(format!(
            "Vulkan rejected the Portal host pointer: {query_result:?}"
        ));
    }

    let mut external_memory_info =
        vk::ExternalMemoryBufferCreateInfo::default().handle_types(handle_type);
    let buffer_info = vk::BufferCreateInfo::default()
        .size(host_size as u64)
        .usage(vk::BufferUsageFlags::STORAGE_BUFFER)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .push_next(&mut external_memory_info);
    let buffer = unsafe { device.device.create_buffer(&buffer_info, None) }
        .map_err(|error| format!("Vulkan host-pointer buffer creation failed: {error:?}"))?;
    let requirements = unsafe { device.device.get_buffer_memory_requirements(buffer) };
    if requirements.size > host_size as u64 {
        unsafe { device.device.destroy_buffer(buffer, None) };
        return Err(format!(
            "Vulkan host-pointer allocation is too small: allocation={host_size}, buffer_requirement={} ",
            requirements.size
        ));
    }
    let memory_properties = unsafe {
        device
            .context
            .instance
            .get_physical_device_memory_properties(device.physical_device)
    };
    let memory_type_index = select_memory_type(
        requirements.memory_type_bits & host_pointer_properties.memory_type_bits,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        vk::MemoryPropertyFlags::empty(),
        &memory_properties,
    )
    .ok_or_else(|| {
        unsafe { device.device.destroy_buffer(buffer, None) };
        "Portal host pointer has no HOST_VISIBLE | HOST_COHERENT Vulkan memory type".to_owned()
    })?;
    let mut import_info = vk::ImportMemoryHostPointerInfoEXT::default()
        .handle_type(handle_type)
        .host_pointer(host_pointer as *mut std::ffi::c_void);
    let allocation_info = vk::MemoryAllocateInfo::default()
        .allocation_size(host_size as u64)
        .memory_type_index(memory_type_index)
        .push_next(&mut import_info);
    let memory = match unsafe { device.device.allocate_memory(&allocation_info, None) } {
        Ok(memory) => memory,
        Err(error) => {
            unsafe { device.device.destroy_buffer(buffer, None) };
            return Err(format!(
                "Vulkan Portal host-memory import failed: {error:?}"
            ));
        }
    };
    if let Err(error) = unsafe { device.device.bind_buffer_memory(buffer, memory, 0) } {
        unsafe {
            device.device.free_memory(memory, None);
            device.device.destroy_buffer(buffer, None);
        }
        return Err(format!("Vulkan host-pointer buffer bind failed: {error:?}"));
    }
    Ok(Arc::new(VulkanDmaBufBuffer {
        device,
        buffer,
        memory,
        size: host_size as u64,
        dmabuf_fd: None,
    }))
}

fn upload_packed_host_source(
    device: Arc<VulkanDmaBufDevice>,
    plane: &[u8],
    offset: usize,
    row_stride: usize,
    visible_row_bytes: usize,
    height: usize,
    packed_size: usize,
) -> Result<VulkanDmaBufBuffer, String> {
    let buffer = create_owned_buffer(
        Arc::clone(&device),
        packed_size as u64,
        vk::BufferUsageFlags::STORAGE_BUFFER,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        vk::MemoryPropertyFlags::empty(),
    )?;
    let mapped = unsafe {
        device.device.map_memory(
            buffer.memory,
            0,
            packed_size as u64,
            vk::MemoryMapFlags::empty(),
        )
    }
    .map_err(|error| format!("Vulkan packed source map failed: {error:?}"))?;
    for row in 0..height {
        let source_start = offset + row * row_stride;
        let destination_start = row * visible_row_bytes;
        unsafe {
            std::ptr::copy_nonoverlapping(
                plane[source_start..source_start + visible_row_bytes].as_ptr(),
                mapped.cast::<u8>().add(destination_start),
                visible_row_bytes,
            );
        }
    }
    unsafe { device.device.unmap_memory(buffer.memory) };
    Ok(buffer)
}

fn create_exportable_dmabuf_buffer(
    device: Arc<VulkanDmaBufDevice>,
    size: vk::DeviceSize,
    usage: vk::BufferUsageFlags,
) -> Result<VulkanDmaBufBuffer, String> {
    if size == 0 {
        return Err("Vulkan export buffer size must be non-zero".into());
    }
    let handle_type = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;
    let mut external_properties = vk::ExternalBufferProperties::default();
    let external_info = vk::PhysicalDeviceExternalBufferInfo::default()
        .flags(vk::BufferCreateFlags::empty())
        .usage(usage)
        .handle_type(handle_type);
    unsafe {
        device
            .context
            .instance
            .get_physical_device_external_buffer_properties(
                device.physical_device,
                &external_info,
                &mut external_properties,
            );
    }
    let external_features = external_properties
        .external_memory_properties
        .external_memory_features;
    if !external_features.contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE) {
        return Err(format!(
            "Vulkan device {} cannot export DMA-BUF for {usage:?} (external features: {external_features:?})",
            device.device_name
        ));
    }

    let mut external_memory =
        vk::ExternalMemoryBufferCreateInfo::default().handle_types(handle_type);
    let buffer_info = vk::BufferCreateInfo::default()
        .size(size)
        .usage(usage)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .push_next(&mut external_memory);
    let buffer = unsafe { device.device.create_buffer(&buffer_info, None) }
        .map_err(|error| format!("Vulkan exportable buffer creation failed: {error:?}"))?;
    let requirements = unsafe { device.device.get_buffer_memory_requirements(buffer) };
    let memory_properties = unsafe {
        device
            .context
            .instance
            .get_physical_device_memory_properties(device.physical_device)
    };
    let Some(memory_type_index) = select_memory_type(
        requirements.memory_type_bits,
        vk::MemoryPropertyFlags::empty(),
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
        &memory_properties,
    ) else {
        unsafe { device.device.destroy_buffer(buffer, None) };
        return Err("no Vulkan memory type can back an exportable DMA-BUF".into());
    };
    let mut export_info = vk::ExportMemoryAllocateInfo::default().handle_types(handle_type);
    let mut dedicated_info = vk::MemoryDedicatedAllocateInfo::default().buffer(buffer);
    let allocation_info = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type_index)
        .push_next(&mut export_info)
        .push_next(&mut dedicated_info);
    let memory = match unsafe { device.device.allocate_memory(&allocation_info, None) } {
        Ok(memory) => memory,
        Err(error) => {
            unsafe { device.device.destroy_buffer(buffer, None) };
            return Err(format!(
                "Vulkan DMA-BUF memory allocation failed: {error:?}"
            ));
        }
    };
    if let Err(error) = unsafe { device.device.bind_buffer_memory(buffer, memory, 0) } {
        unsafe {
            device.device.free_memory(memory, None);
            device.device.destroy_buffer(buffer, None);
        }
        return Err(format!("Vulkan DMA-BUF memory bind failed: {error:?}"));
    }

    let fd_loader =
        ash::khr::external_memory_fd::Device::new(&device.context.instance, &device.device);
    let fd_info = vk::MemoryGetFdInfoKHR::default()
        .memory(memory)
        .handle_type(handle_type);
    let raw_fd = match unsafe { fd_loader.get_memory_fd(&fd_info) } {
        Ok(fd) => fd,
        Err(error) => {
            unsafe {
                device.device.free_memory(memory, None);
                device.device.destroy_buffer(buffer, None);
            }
            return Err(format!("Vulkan DMA-BUF export failed: {error:?}"));
        }
    };
    // SAFETY: vkGetMemoryFdKHR returns a new file descriptor owned by caller.
    let dmabuf_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    Ok(VulkanDmaBufBuffer {
        device,
        buffer,
        memory,
        size,
        dmabuf_fd: Some(dmabuf_fd),
    })
}

fn readback_exported_video_buffer(
    buffer: &Arc<VulkanDmaBufBuffer>,
    visible_bytes: usize,
) -> Result<Vec<u8>, String> {
    let device = Arc::clone(&buffer.device);
    if visible_bytes == 0 || visible_bytes as u64 > buffer.size {
        return Err("Vulkan NV12 readback range is outside the buffer".into());
    }
    if device.queue_quarantined.load(Ordering::Acquire) {
        return Err("Vulkan device is quarantined after an unfinished DMA-BUF submission".into());
    }
    let _processing_guard = device
        .processing_lock
        .lock()
        .map_err(|_| "Vulkan DMA-BUF processing lock was poisoned".to_owned())?;
    let staging = create_owned_buffer(
        Arc::clone(&device),
        visible_bytes as u64,
        vk::BufferUsageFlags::TRANSFER_DST,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        vk::MemoryPropertyFlags::empty(),
    )?;
    let mut frame_resources = VulkanDmaBufFrameResources {
        device: Arc::clone(&device),
        command_pool: vk::CommandPool::null(),
        descriptor_pool: vk::DescriptorPool::null(),
        fence: vk::Fence::null(),
        input_sync_semaphore: vk::Semaphore::null(),
    };
    let command_pool = unsafe {
        device.device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(device.queue_family_index)
                .flags(vk::CommandPoolCreateFlags::TRANSIENT),
            None,
        )
    }
    .map_err(|error| format!("Vulkan readback command pool creation failed: {error:?}"))?;
    frame_resources.command_pool = command_pool;
    let command_buffers = unsafe {
        device.device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("Vulkan readback command allocation failed: {error:?}"))?;
    let fence = unsafe {
        device
            .device
            .create_fence(&vk::FenceCreateInfo::default(), None)
    }
    .map_err(|error| format!("Vulkan readback fence creation failed: {error:?}"))?;
    frame_resources.fence = fence;
    let command_buffer = command_buffers[0];
    unsafe {
        device.device.begin_command_buffer(
            command_buffer,
            &vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
        )
    }
    .map_err(|error| format!("Vulkan readback command begin failed: {error:?}"))?;
    let acquire = [vk::BufferMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::empty())
        .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
        .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
        .dst_queue_family_index(device.queue_family_index)
        .buffer(buffer.buffer)
        .offset(0)
        .size(visible_bytes as u64)];
    unsafe {
        device.device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &acquire,
            &[],
        );
        device.device.cmd_copy_buffer(
            command_buffer,
            buffer.buffer,
            staging.buffer,
            &[vk::BufferCopy::default().size(visible_bytes as u64)],
        );
    }
    let release = [vk::BufferMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::TRANSFER_READ)
        .dst_access_mask(vk::AccessFlags::empty())
        .src_queue_family_index(device.queue_family_index)
        .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
        .buffer(buffer.buffer)
        .offset(0)
        .size(visible_bytes as u64)];
    let staging_to_host = [vk::BufferMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
        .dst_access_mask(vk::AccessFlags::HOST_READ)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .buffer(staging.buffer)
        .offset(0)
        .size(visible_bytes as u64)];
    unsafe {
        device.device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            vk::DependencyFlags::empty(),
            &[],
            &release,
            &[],
        );
        device.device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::HOST,
            vk::DependencyFlags::empty(),
            &[],
            &staging_to_host,
            &[],
        );
        device
            .device
            .end_command_buffer(command_buffer)
            .map_err(|error| format!("Vulkan readback command end failed: {error:?}"))?;
    }
    let command_buffers = [command_buffer];
    let submit_info = vk::SubmitInfo::default().command_buffers(&command_buffers);
    let queue_guard = device
        .queue_submit_lock
        .lock()
        .map_err(|_| "Vulkan queue submission lock was poisoned".to_owned())?;
    let submit_result = unsafe {
        device
            .device
            .queue_submit(device.queue, &[submit_info], frame_resources.fence)
    };
    drop(queue_guard);
    submit_result.map_err(|error| format!("Vulkan readback submit failed: {error:?}"))?;
    if let Err(error) = unsafe {
        device
            .device
            .wait_for_fences(&[frame_resources.fence], true, 5_000_000_000)
    } {
        device.queue_quarantined.store(true, Ordering::Release);
        quarantine_until_queue_idle(
            Arc::clone(&device),
            (Arc::clone(buffer), staging, frame_resources),
        );
        return Err(format!(
            "Vulkan NV12 readback wait failed: {error:?}; device quarantined until the submitted work is idle"
        ));
    }
    let mapped = unsafe {
        device.device.map_memory(
            staging.memory,
            0,
            visible_bytes as u64,
            vk::MemoryMapFlags::empty(),
        )
    }
    .map_err(|error| format!("Vulkan NV12 readback map failed: {error:?}"))?;
    // SAFETY: the staging buffer is host coherent and the fence completed.
    let output = unsafe { std::slice::from_raw_parts(mapped.cast::<u8>(), visible_bytes).to_vec() };
    unsafe { device.device.unmap_memory(staging.memory) };
    drop(frame_resources);
    Ok(output)
}

fn import_dmabuf_as_storage_buffer(
    device: Arc<VulkanDmaBufDevice>,
    descriptor: LinuxDmaBufPlaneDescriptor<'_>,
) -> Result<VulkanDmaBufBuffer, String> {
    if descriptor.row_stride() == 0 {
        return Err("DMA-BUF descriptor has an invalid row stride".into());
    }
    import_dmabuf_fd_as_storage_buffer(
        device,
        descriptor.fd(),
        descriptor.offset(),
        descriptor.size(),
    )
}

fn import_dmabuf_fd_as_storage_buffer(
    device: Arc<VulkanDmaBufDevice>,
    fd: RawFd,
    offset: usize,
    size: usize,
) -> Result<VulkanDmaBufBuffer, String> {
    if fd < 0 {
        return Err("DMA-BUF descriptor has an invalid fd".into());
    }
    let end = offset
        .checked_add(size)
        .ok_or_else(|| "DMA-BUF descriptor range overflows".to_owned())?;
    if end == 0 || !end.is_multiple_of(4) || !offset.is_multiple_of(4) {
        return Err("packed DMA-BUF offset and extent must be four-byte aligned".into());
    }

    let mut external_properties = vk::ExternalBufferProperties::default();
    let external_info = vk::PhysicalDeviceExternalBufferInfo::default()
        .flags(vk::BufferCreateFlags::empty())
        .usage(vk::BufferUsageFlags::STORAGE_BUFFER)
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    unsafe {
        device
            .context
            .instance
            .get_physical_device_external_buffer_properties(
                device.physical_device,
                &external_info,
                &mut external_properties,
            );
    }
    let external_features = external_properties
        .external_memory_properties
        .external_memory_features;
    if !external_features.contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE) {
        return Err(format!(
            "Vulkan device does not support DMA-BUF storage-buffer import (external features: {external_features:?})"
        ));
    }

    let mut external_memory = vk::ExternalMemoryBufferCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let buffer_info = vk::BufferCreateInfo::default()
        .size(end as u64)
        .usage(vk::BufferUsageFlags::STORAGE_BUFFER)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .push_next(&mut external_memory);
    let buffer = unsafe { device.device.create_buffer(&buffer_info, None) }
        .map_err(|error| format!("Vulkan external DMA-BUF buffer creation failed: {error:?}"))?;
    let requirements = unsafe { device.device.get_buffer_memory_requirements(buffer) };
    let memory_properties = unsafe {
        device
            .context
            .instance
            .get_physical_device_memory_properties(device.physical_device)
    };
    let fd_loader =
        ash::khr::external_memory_fd::Device::new(&device.context.instance, &device.device);
    let mut fd_properties = vk::MemoryFdPropertiesKHR::default();
    if let Err(error) = unsafe {
        fd_loader.get_memory_fd_properties(
            vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
            fd,
            &mut fd_properties,
        )
    } {
        unsafe { device.device.destroy_buffer(buffer, None) };
        return Err(format!("Vulkan rejected DMA-BUF buffer fd: {error:?}"));
    }
    let type_bits = requirements.memory_type_bits & fd_properties.memory_type_bits;
    let memory_type_index = match (0..memory_properties.memory_type_count)
        .find(|index| type_bits & (1 << index) != 0)
    {
        Some(index) => index,
        None => {
            unsafe { device.device.destroy_buffer(buffer, None) };
            return Err("no Vulkan memory type can bind the imported DMA-BUF buffer".into());
        }
    };
    let duplicate = match duplicate_cloexec(fd) {
        Ok(duplicate) => duplicate,
        Err(error) => {
            unsafe { device.device.destroy_buffer(buffer, None) };
            return Err(error);
        }
    };
    let duplicate_raw = duplicate.as_raw_fd();
    let mut import_info = vk::ImportMemoryFdInfoKHR::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
        .fd(duplicate_raw);
    let mut dedicated_info = vk::MemoryDedicatedAllocateInfo::default().buffer(buffer);
    let allocate_info = vk::MemoryAllocateInfo::default()
        .allocation_size(requirements.size)
        .memory_type_index(memory_type_index)
        .push_next(&mut import_info)
        .push_next(&mut dedicated_info);
    let memory = match unsafe { device.device.allocate_memory(&allocate_info, None) } {
        Ok(memory) => {
            // Vulkan owns the duplicate after a successful DMA-BUF import.
            std::mem::forget(duplicate);
            memory
        }
        Err(error) => {
            unsafe { device.device.destroy_buffer(buffer, None) };
            return Err(format!("Vulkan DMA-BUF buffer import failed: {error:?}"));
        }
    };
    if let Err(error) = unsafe { device.device.bind_buffer_memory(buffer, memory, 0) } {
        unsafe {
            device.device.free_memory(memory, None);
            device.device.destroy_buffer(buffer, None);
        }
        return Err(format!("Vulkan DMA-BUF buffer bind failed: {error:?}"));
    }
    Ok(VulkanDmaBufBuffer {
        device,
        buffer,
        memory,
        size: end as u64,
        dmabuf_fd: None,
    })
}

fn select_memory_type(
    type_bits: u32,
    required: vk::MemoryPropertyFlags,
    preferred: vk::MemoryPropertyFlags,
    properties: &vk::PhysicalDeviceMemoryProperties,
) -> Option<u32> {
    let candidates = (0..properties.memory_type_count)
        .filter(|index| type_bits & (1 << index) != 0)
        .filter(|index| {
            properties.memory_types[*index as usize]
                .property_flags
                .contains(required)
        });
    candidates
        .clone()
        .find(|index| {
            properties.memory_types[*index as usize]
                .property_flags
                .contains(preferred)
        })
        .or_else(|| candidates.into_iter().next())
}

#[repr(C)]
struct DmaBufExportSyncFile {
    flags: u32,
    fd: i32,
}

const DMA_BUF_SYNC_READ: u32 = 1;
const DMA_BUF_IOCTL_EXPORT_SYNC_FILE: libc::c_ulong = 0xc008_6202;

fn export_dmabuf_read_sync_file(fd: RawFd) -> Result<Option<OwnedFd>, String> {
    let mut sync_file = DmaBufExportSyncFile {
        flags: DMA_BUF_SYNC_READ,
        fd: -1,
    };
    // SAFETY: the ioctl reads/writes the repr(C) UAPI structure and leaves the
    // borrowed DMA-BUF descriptor owned by the frame lease.
    let result = unsafe {
        libc::ioctl(
            fd,
            DMA_BUF_IOCTL_EXPORT_SYNC_FILE,
            &mut sync_file as *mut DmaBufExportSyncFile,
        )
    };
    if result < 0 {
        return Err(format!(
            "could not export DMA-BUF acquire sync-file: {}",
            std::io::Error::last_os_error()
        ));
    }
    if sync_file.fd < 0 {
        return Ok(None);
    }
    // SAFETY: DMA_BUF_IOCTL_EXPORT_SYNC_FILE returns a new owned descriptor.
    Ok(Some(unsafe { OwnedFd::from_raw_fd(sync_file.fd) }))
}

fn import_dmabuf_acquire_semaphore(
    device: &VulkanDmaBufDevice,
    dmabuf_fd: RawFd,
) -> Result<vk::Semaphore, String> {
    if !device.has_sync_fd_semaphore {
        return Err("Vulkan device does not advertise VK_KHR_external_semaphore_fd".into());
    }
    let mut semaphore_properties = vk::ExternalSemaphoreProperties::default();
    let semaphore_info = vk::PhysicalDeviceExternalSemaphoreInfo::default()
        .handle_type(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD);
    unsafe {
        device
            .context
            .instance
            .get_physical_device_external_semaphore_properties(
                device.physical_device,
                &semaphore_info,
                &mut semaphore_properties,
            );
    }
    if !semaphore_properties
        .external_semaphore_features
        .contains(vk::ExternalSemaphoreFeatureFlags::IMPORTABLE)
    {
        return Err("Vulkan device cannot import sync-file semaphores".into());
    }
    let Some(sync_file) = export_dmabuf_read_sync_file(dmabuf_fd)? else {
        return Ok(vk::Semaphore::null());
    };
    let semaphore = unsafe {
        device
            .device
            .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
    }
    .map_err(|error| format!("Vulkan acquire semaphore creation failed: {error:?}"))?;
    let duplicate_fd = sync_file.as_raw_fd();
    let import_info = vk::ImportSemaphoreFdInfoKHR::default()
        .semaphore(semaphore)
        .flags(vk::SemaphoreImportFlags::TEMPORARY)
        .handle_type(vk::ExternalSemaphoreHandleTypeFlags::SYNC_FD)
        .fd(duplicate_fd);
    let loader =
        ash::khr::external_semaphore_fd::Device::new(&device.context.instance, &device.device);
    match unsafe { loader.import_semaphore_fd(&import_info) } {
        Ok(()) => {
            // Vulkan owns the sync-file descriptor after a successful import.
            std::mem::forget(sync_file);
            Ok(semaphore)
        }
        Err(error) => {
            unsafe { device.device.destroy_semaphore(semaphore, None) };
            Err(format!(
                "Vulkan could not import DMA-BUF sync-file: {error:?}"
            ))
        }
    }
}

#[derive(Clone)]
enum PackedComputeSource<'a> {
    DmaBuf(LinuxDmaBufPlaneDescriptor<'a>),
    /// A BGRA frame previously composed into a Vulkan-exported storage buffer.
    ExportedVulkan(Arc<VulkanDmaBufBuffer>),
    HostMapped {
        plane: &'a [u8],
        offset: usize,
        row_stride: usize,
        portal_host_allocation: Option<(
            &'a LinuxPortalNativeVideoFrame,
            super::screencast::LinuxPortalHostAllocation,
        )>,
    },
}

fn compose_native_nv12_on_device(
    device: Arc<VulkanDmaBufDevice>,
    width: u32,
    height: u32,
    tiles: &[LinuxVulkanCompositionTile],
    timestamp_skew_ns: u64,
) -> Result<LinuxVulkanCompositionSubmission, String> {
    let _processing_guard = device
        .processing_lock
        .lock()
        .map_err(|_| "Vulkan DMA-BUF processing lock was poisoned".to_owned())?;
    if device.queue_quarantined.load(Ordering::Acquire) {
        return Err("Vulkan device is quarantined after unfinished DMA-BUF work".into());
    }
    if !device.has_foreign_queue_family {
        return Err("Vulkan device does not advertise VK_EXT_queue_family_foreign".into());
    }
    let pipeline = device
        .native_composition_pipeline
        .as_ref()
        .map_err(Clone::clone)?;
    let mut input_buffers = Vec::with_capacity(tiles.len());
    let mut native_source_bytes_read = 0_u64;
    let mut native_source_imports = 0_usize;
    let mut tile_parameters = Vec::with_capacity(tiles.len());

    for (index, tile) in tiles.iter().enumerate() {
        let metadata = tile.frame.metadata();
        let format = &metadata.format;
        if format.pixel_format != PixelFormat::Nv12
            || format.width == 0
            || format.height == 0
            || !format.width.is_multiple_of(2)
            || !format.height.is_multiple_of(2)
            || format.planes.len() != 2
        {
            return Err(format!(
                "native composition tile {index} must be a two-plane even-sized NV12 frame"
            ));
        }
        let native = tile
            .frame
            .native_resource()
            .ok_or_else(|| format!("native composition tile {index} has no GPU resource"))?
            .as_any()
            .downcast_ref::<LinuxVulkanDmaBufVideoFrame>()
            .ok_or_else(|| {
                format!("native composition tile {index} is not a Vulkan DMA-BUF frame")
            })?;
        if native.buffer.size < native.visible_bytes as u64 {
            return Err(format!(
                "native composition tile {index} DMA-BUF is shorter than its visible NV12 payload"
            ));
        }
        let input = if Arc::ptr_eq(&native.buffer.device, &device) {
            Arc::clone(&native.buffer)
        } else {
            let fd = native
                .dma_buf_fd()
                .ok_or_else(|| format!("native composition tile {index} has no DMA-BUF fd"))?;
            native_source_imports = native_source_imports.saturating_add(1);
            Arc::new(import_dmabuf_fd_as_storage_buffer(
                Arc::clone(&device),
                fd,
                0,
                native.visible_bytes,
            )?)
        };
        if input.size
            > unsafe {
                device
                    .context
                    .instance
                    .get_physical_device_properties(device.physical_device)
                    .limits
                    .max_storage_buffer_range as u64
            }
        {
            return Err(format!(
                "native composition tile {index} exceeds Vulkan maxStorageBufferRange"
            ));
        }
        input_buffers.push(input);
        native_source_bytes_read =
            native_source_bytes_read.saturating_add(native.visible_bytes as u64);

        let y_plane = &format.planes[0];
        let uv_plane = &format.planes[1];
        let (matrix, primaries, transfer) = effective_nv12_colorimetry(format.colorimetry)?;
        let primaries = composition_primaries_code(primaries).map_err(|error| {
            format!("native composition tile {index} color primaries are unsupported: {error}")
        })?;
        tile_parameters.push([
            format.width,
            format.height,
            tile.destination.x,
            tile.destination.y,
            tile.destination.width,
            tile.destination.height,
            u32::try_from(y_plane.offset.unwrap_or_default())
                .map_err(|_| format!("native composition tile {index} Y offset is too large"))?,
            u32::try_from(uv_plane.offset.unwrap_or_default())
                .map_err(|_| format!("native composition tile {index} UV offset is too large"))?,
            u32::try_from(y_plane.row_stride)
                .map_err(|_| format!("native composition tile {index} Y stride is too large"))?,
            u32::try_from(uv_plane.row_stride)
                .map_err(|_| format!("native composition tile {index} UV stride is too large"))?,
            matrix,
            u32::from(format.colorimetry.range == ColorRange::Full),
            transfer,
            primaries,
            0,
            0,
        ]);
    }

    let output_bytes = width
        .checked_mul(height)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "native composition output size overflow".to_owned())?;
    if output_bytes == 0 || !output_bytes.is_multiple_of(4) {
        return Err("native composition output must have a non-zero word-aligned size".into());
    }
    let max_storage_buffer_range = unsafe {
        device
            .context
            .instance
            .get_physical_device_properties(device.physical_device)
            .limits
            .max_storage_buffer_range as u64
    };
    if output_bytes as u64 > max_storage_buffer_range {
        return Err("native composition output exceeds Vulkan maxStorageBufferRange".into());
    }
    let output_buffer = Arc::new(create_exportable_dmabuf_buffer(
        Arc::clone(&device),
        output_bytes as u64,
        vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC,
    )?);
    let parameters_size = (16 + MAX_COMPOSITION_TILES * 64) as u64;
    let parameters_buffer = create_owned_buffer(
        Arc::clone(&device),
        parameters_size,
        vk::BufferUsageFlags::UNIFORM_BUFFER,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        vk::MemoryPropertyFlags::empty(),
    )?;
    let mut parameters = Vec::with_capacity(parameters_size as usize);
    for value in [width, height, tiles.len() as u32, 0] {
        parameters.extend_from_slice(&value.to_le_bytes());
    }
    for index in 0..MAX_COMPOSITION_TILES {
        if let Some(tile) = tile_parameters.get(index) {
            for value in tile {
                parameters.extend_from_slice(&value.to_le_bytes());
            }
        } else {
            parameters.extend_from_slice(&[0; 64]);
        }
    }
    let mapped = unsafe {
        device.device.map_memory(
            parameters_buffer.memory,
            0,
            parameters_size,
            vk::MemoryMapFlags::empty(),
        )
    }
    .map_err(|error| format!("native composition parameters map failed: {error:?}"))?;
    unsafe {
        std::ptr::copy_nonoverlapping(parameters.as_ptr(), mapped.cast::<u8>(), parameters.len());
        device.device.unmap_memory(parameters_buffer.memory);
    }

    let pool_sizes = [
        vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count((MAX_COMPOSITION_TILES + 1) as u32),
        vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::UNIFORM_BUFFER)
            .descriptor_count(1),
    ];
    let descriptor_pool = unsafe {
        device.device.create_descriptor_pool(
            &vk::DescriptorPoolCreateInfo::default()
                .max_sets(1)
                .pool_sizes(&pool_sizes),
            None,
        )
    }
    .map_err(|error| format!("native composition descriptor pool failed: {error:?}"))?;
    let mut frame_resources = VulkanDmaBufFrameResources {
        device: Arc::clone(&device),
        command_pool: vk::CommandPool::null(),
        descriptor_pool,
        fence: vk::Fence::null(),
        input_sync_semaphore: vk::Semaphore::null(),
    };
    let layouts = [pipeline.descriptor_set_layout];
    let descriptor_set = unsafe {
        device.device.allocate_descriptor_sets(
            &vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(descriptor_pool)
                .set_layouts(&layouts),
        )
    }
    .map_err(|error| format!("native composition descriptor set failed: {error:?}"))?[0];

    let placeholder = Arc::clone(&input_buffers[0]);
    let mut descriptor_infos = Vec::with_capacity(MAX_COMPOSITION_TILES + 2);
    for index in 0..MAX_COMPOSITION_TILES {
        let buffer = input_buffers.get(index).unwrap_or(&placeholder);
        descriptor_infos.push(
            vk::DescriptorBufferInfo::default()
                .buffer(buffer.buffer)
                .offset(0)
                .range(buffer.size),
        );
    }
    descriptor_infos.push(
        vk::DescriptorBufferInfo::default()
            .buffer(output_buffer.buffer)
            .offset(0)
            .range(output_bytes as u64),
    );
    descriptor_infos.push(
        vk::DescriptorBufferInfo::default()
            .buffer(parameters_buffer.buffer)
            .offset(0)
            .range(parameters_size),
    );
    let writes: Vec<_> = descriptor_infos
        .iter()
        .enumerate()
        .map(|(binding, info)| {
            vk::WriteDescriptorSet::default()
                .dst_set(descriptor_set)
                .dst_binding(binding as u32)
                .descriptor_type(if binding == MAX_COMPOSITION_TILES + 1 {
                    vk::DescriptorType::UNIFORM_BUFFER
                } else {
                    vk::DescriptorType::STORAGE_BUFFER
                })
                .buffer_info(std::slice::from_ref(info))
        })
        .collect();
    unsafe { device.device.update_descriptor_sets(&writes, &[]) };

    let command_pool = unsafe {
        device.device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(device.queue_family_index)
                .flags(vk::CommandPoolCreateFlags::TRANSIENT),
            None,
        )
    }
    .map_err(|error| format!("native composition command pool failed: {error:?}"))?;
    frame_resources.command_pool = command_pool;
    let command_buffers = unsafe {
        device.device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("native composition command buffer failed: {error:?}"))?;
    let fence = unsafe {
        device
            .device
            .create_fence(&vk::FenceCreateInfo::default(), None)
    }
    .map_err(|error| format!("native composition fence failed: {error:?}"))?;
    frame_resources.fence = fence;
    let command_buffer = command_buffers[0];
    unsafe {
        device.device.begin_command_buffer(
            command_buffer,
            &vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
        )
    }
    .map_err(|error| format!("native composition command begin failed: {error:?}"))?;
    let acquire_sources: Vec<_> = input_buffers
        .iter()
        .map(|buffer| {
            vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(vk::AccessFlags::SHADER_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                .dst_queue_family_index(device.queue_family_index)
                .buffer(buffer.buffer)
                .offset(0)
                .size(buffer.size)
        })
        .collect();
    unsafe {
        device.device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::DependencyFlags::empty(),
            &[],
            &acquire_sources,
            &[],
        );
        device.device.cmd_bind_pipeline(
            command_buffer,
            vk::PipelineBindPoint::COMPUTE,
            pipeline.pipeline,
        );
        device.device.cmd_bind_descriptor_sets(
            command_buffer,
            vk::PipelineBindPoint::COMPUTE,
            pipeline.pipeline_layout,
            0,
            &[descriptor_set],
            &[],
        );
        device
            .device
            .cmd_dispatch(command_buffer, width.div_ceil(16), height.div_ceil(8), 1);
    }
    let mut release_barriers: Vec<_> = input_buffers
        .iter()
        .map(|buffer| {
            vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_READ)
                .dst_access_mask(vk::AccessFlags::empty())
                .src_queue_family_index(device.queue_family_index)
                .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                .buffer(buffer.buffer)
                .offset(0)
                .size(buffer.size)
        })
        .collect();
    let output_barrier = vk::BufferMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::SHADER_WRITE)
        .dst_access_mask(vk::AccessFlags::empty())
        .src_queue_family_index(device.queue_family_index)
        .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
        .buffer(output_buffer.buffer)
        .offset(0)
        .size(output_bytes as u64);
    unsafe {
        device.device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            vk::DependencyFlags::empty(),
            &[],
            &{
                release_barriers.push(output_barrier);
                release_barriers
            },
            &[],
        );
        device
            .device
            .end_command_buffer(command_buffer)
            .map_err(|error| format!("native composition command end failed: {error:?}"))?;
    }
    let command_buffers = [command_buffer];
    let submit_info = vk::SubmitInfo::default().command_buffers(&command_buffers);
    let queue_guard = device
        .queue_submit_lock
        .lock()
        .map_err(|_| "Vulkan queue submission lock was poisoned".to_owned())?;
    let submit_result = unsafe {
        device
            .device
            .queue_submit(device.queue, &[submit_info], frame_resources.fence)
    };
    drop(queue_guard);
    submit_result.map_err(|error| format!("native composition submit failed: {error:?}"))?;
    if let Err(error) = unsafe {
        device
            .device
            .wait_for_fences(&[frame_resources.fence], true, 5_000_000_000)
    } {
        device.queue_quarantined.store(true, Ordering::Release);
        let in_flight = (
            input_buffers,
            output_buffer,
            parameters_buffer,
            frame_resources,
            tiles
                .iter()
                .map(|tile| tile.frame.clone())
                .collect::<Vec<_>>(),
        );
        quarantine_until_queue_idle(Arc::clone(&device), in_flight);
        return Err(format!(
            "native composition fence wait failed: {error:?}; device quarantined until queue idle"
        ));
    }

    let timestamp_ns = tiles
        .iter()
        .map(|tile| tile.frame.metadata().timestamp_ns)
        .max()
        .unwrap_or_default();
    let sequence = tiles
        .iter()
        .map(|tile| tile.frame.metadata().sequence)
        .max()
        .unwrap_or_default();
    let clock_domain = tiles
        .first()
        .map(|tile| tile.frame.metadata().clock_domain)
        .ok_or_else(|| "native composition has no source tiles".to_owned())?;
    let frame = VideoFrame::from_native(
        VideoFrameMetadata {
            sequence,
            timestamp_ns,
            clock_domain,
            format: VideoFormat {
                pixel_format: PixelFormat::Bgra8,
                width,
                height,
                planes: vec![VideoPlaneLayout {
                    offset: Some(0),
                    row_stride: width as usize * 4,
                    rows: height as usize,
                }],
                colorimetry: Colorimetry {
                    primaries: ColorPrimaries::Bt709,
                    transfer: TransferFunction::Srgb,
                    matrix: MatrixCoefficients::Identity,
                    range: ColorRange::Full,
                },
                bit_depth: 8,
            },
        },
        Arc::new(LinuxVulkanDmaBufVideoFrame {
            buffer: output_buffer,
            pixel_format: PixelFormat::Bgra8,
            width,
            height,
            visible_bytes: output_bytes as usize,
            device_identity: device.device_name.clone(),
        }),
    )
    .map_err(|error| format!("Vulkan produced an invalid native composition: {error}"))?;

    Ok(LinuxVulkanCompositionSubmission {
        frame,
        metrics: LinuxVulkanCompositionMetrics {
            adapter_name: device.device_name.clone(),
            adapter_driver: format!("Vulkan driver version {}", device_driver_version(&device)),
            tiles_composed: tiles.len(),
            timestamp_skew_ns,
            source_bytes_read: 0,
            native_source_bytes_read,
            native_source_imports,
            row_pack_bytes_copied: 0,
            upload_bytes: 0,
            readback_bytes: 0,
            native_output: true,
            native_composition_fallback_reason: None,
            compute_dispatches: 1,
            source_tiles_retained_through_completion: tiles.len(),
        },
    })
}

fn process_packed_frame_on_device(
    device: Arc<VulkanDmaBufDevice>,
    source_frame: &VideoFrame,
    source: PackedComputeSource<'_>,
) -> Result<LinuxVulkanVideoProcessSubmission, String> {
    let _processing_guard = device
        .processing_lock
        .lock()
        .map_err(|_| "Vulkan DMA-BUF processing lock was poisoned".to_owned())?;
    if device.queue_quarantined.load(Ordering::Acquire) {
        return Err("Vulkan device is quarantined after an unfinished DMA-BUF submission".into());
    }
    let source_metadata = source_frame.metadata();
    let source_format = &source_metadata.format;
    let width = source_format.width;
    let height = source_format.height;
    let pixel_format = source_format.pixel_format;
    let bytes_per_pixel = match pixel_format {
        PixelFormat::Yuyv => 2,
        PixelFormat::Bgra8 => 4,
        unsupported => {
            return Err(format!(
                "direct packed DMA-BUF compute does not support {unsupported:?}"
            ));
        }
    };
    if width == 0 || height == 0 || !width.is_multiple_of(4) || !height.is_multiple_of(2) {
        return Err(format!(
            "DMA-BUF packed compute requires width divisible by 4 and even height, got {width}x{height}"
        ));
    }
    let visible_row_bytes = (width as usize)
        .checked_mul(bytes_per_pixel)
        .ok_or_else(|| "packed video row byte count overflow".to_owned())?;
    let (source_row_stride, source_offset, dma_buf_fd, portal_host_allocation) = match &source {
        PackedComputeSource::DmaBuf(descriptor) => {
            let required_source_bytes = descriptor
                .row_stride()
                .checked_mul(height as usize)
                .ok_or_else(|| "packed DMA-BUF source range overflow".to_owned())?;
            descriptor
                .offset()
                .checked_add(required_source_bytes)
                .ok_or_else(|| "packed DMA-BUF source range overflow".to_owned())?;
            if descriptor.row_stride() < visible_row_bytes
                || descriptor.row_stride() != source_format.planes[0].row_stride
                || !descriptor.row_stride().is_multiple_of(4)
                || !descriptor.offset().is_multiple_of(4)
                || descriptor.size() < required_source_bytes
            {
                return Err(format!(
                    "packed DMA-BUF layout is incompatible with direct compute: stride={}, minimum={visible_row_bytes}, offset={}, size={}, required={required_source_bytes}",
                    descriptor.row_stride(),
                    descriptor.offset(),
                    descriptor.size(),
                ));
            }
            if !device.has_foreign_queue_family {
                return Err("Vulkan device does not advertise VK_EXT_queue_family_foreign".into());
            }
            if descriptor.modifier() != 0 {
                return Err(format!(
                    "direct packed storage-buffer compute requires linear DMA-BUF modifier 0, got {:#018x}",
                    descriptor.modifier()
                ));
            }
            (
                descriptor.row_stride(),
                descriptor.offset(),
                Some(descriptor.fd()),
                None,
            )
        }
        PackedComputeSource::ExportedVulkan(buffer) => {
            let row_stride = source_format.planes[0].row_stride;
            let required_source_bytes = row_stride
                .checked_mul(height.saturating_sub(1) as usize)
                .and_then(|prefix| prefix.checked_add(visible_row_bytes))
                .ok_or_else(|| "Vulkan BGRA source range overflow".to_owned())?;
            if pixel_format != PixelFormat::Bgra8
                || row_stride < visible_row_bytes
                || !row_stride.is_multiple_of(4)
                || buffer.size < required_source_bytes as u64
            {
                return Err(
                    "Vulkan BGRA DMA-BUF layout is incompatible with direct compute".into(),
                );
            }
            if !device.has_foreign_queue_family {
                return Err("Vulkan device does not advertise VK_EXT_queue_family_foreign".into());
            }
            (row_stride, 0, None, None)
        }
        PackedComputeSource::HostMapped {
            plane,
            offset,
            row_stride,
            portal_host_allocation,
        } => {
            let (plane, offset, row_stride, portal_host_allocation) =
                (*plane, *offset, *row_stride, *portal_host_allocation);
            let required_source_bytes = row_stride
                .checked_mul(height.saturating_sub(1) as usize)
                .and_then(|prefix| prefix.checked_add(visible_row_bytes))
                .ok_or_else(|| "packed host source range overflow".to_owned())?;
            let source_end = offset
                .checked_add(required_source_bytes)
                .ok_or_else(|| "packed host source range overflow".to_owned())?;
            if row_stride < visible_row_bytes
                || row_stride != source_format.planes[0].row_stride
                || !row_stride.is_multiple_of(4)
                || plane.get(offset..source_end).is_none()
            {
                return Err(format!(
                    "packed host frame layout is incompatible with compute: stride={row_stride}, minimum={visible_row_bytes}, offset={offset}, required={required_source_bytes}"
                ));
            }
            (row_stride, offset, None, portal_host_allocation)
        }
    };
    let compute_pipeline = device.compute_pipeline.as_ref().map_err(Clone::clone)?;
    let input_sync_semaphore = if let Some(fd) = dma_buf_fd {
        import_dmabuf_acquire_semaphore(&device, fd)?
    } else {
        vk::Semaphore::null()
    };
    let mut frame_resources = VulkanDmaBufFrameResources {
        device: Arc::clone(&device),
        command_pool: vk::CommandPool::null(),
        descriptor_pool: vk::DescriptorPool::null(),
        fence: vk::Fence::null(),
        input_sync_semaphore,
    };
    let (
        input_buffer,
        input_is_foreign,
        input_is_host_pointer,
        input_upload_bytes,
        input_row_pack_bytes,
        host_pointer_source_offset,
        host_pointer_import_fallback_reason,
        host_pointer_import_cache_hit,
    ) = match source {
        PackedComputeSource::DmaBuf(descriptor) => (
            Arc::new(import_dmabuf_as_storage_buffer(
                Arc::clone(&device),
                descriptor,
            )?),
            true,
            false,
            0,
            0,
            None,
            None,
            false,
        ),
        PackedComputeSource::ExportedVulkan(buffer) => {
            let input = if Arc::ptr_eq(&buffer.device, &device) {
                Arc::clone(&buffer)
            } else {
                let fd = buffer
                    .dmabuf_fd
                    .as_ref()
                    .ok_or_else(|| "Vulkan BGRA output has no exported DMA-BUF".to_owned())?
                    .as_raw_fd();
                Arc::new(import_dmabuf_fd_as_storage_buffer(
                    Arc::clone(&device),
                    fd,
                    0,
                    visible_row_bytes
                        .checked_mul(height as usize)
                        .ok_or_else(|| "Vulkan BGRA import size overflow".to_owned())?,
                )?)
            };
            (input, true, false, 0, 0, None, None, false)
        }
        PackedComputeSource::HostMapped {
            plane,
            offset,
            row_stride,
            portal_host_allocation: _,
        } => {
            let packed_size = visible_row_bytes
                .checked_mul(height as usize)
                .ok_or_else(|| "packed host upload size overflow".to_owned())?;
            let host_pointer_result = portal_host_allocation.and_then(|(portal, allocation)| {
                let source_end = allocation.plane_offset.checked_add(
                    row_stride
                        .checked_mul(height.saturating_sub(1) as usize)?
                        .checked_add(visible_row_bytes)?,
                )?;
                (source_end <= allocation.size).then_some((portal, allocation))
            });
            let mut host_pointer_import_fallback_reason = None;
            let imported_host_pointer = if let Some((portal, allocation)) = host_pointer_result {
                let key = (
                    device.physical_device.as_raw(),
                    allocation.base,
                    allocation.size,
                );
                match portal.get_or_create_gpu_import(key, || {
                    import_host_pointer_as_storage_buffer(
                        Arc::clone(&device),
                        allocation.base,
                        allocation.size,
                    )
                }) {
                    Ok((buffer, cache_hit)) => Some((buffer, allocation.plane_offset, cache_hit)),
                    Err(error) => {
                        host_pointer_import_fallback_reason = Some(error);
                        None
                    }
                }
            } else if portal_host_allocation.is_some() {
                host_pointer_import_fallback_reason = Some(
                    "Portal host allocation does not contain the complete packed frame range"
                        .into(),
                );
                None
            } else {
                None
            };
            if let Some((buffer, plane_offset, cache_hit)) = imported_host_pointer {
                (
                    buffer,
                    false,
                    true,
                    0,
                    0,
                    Some(plane_offset),
                    host_pointer_import_fallback_reason,
                    cache_hit,
                )
            } else {
                let buffer = upload_packed_host_source(
                    Arc::clone(&device),
                    plane,
                    offset,
                    row_stride,
                    visible_row_bytes,
                    height as usize,
                    packed_size,
                )?;
                let copied = packed_size as u64;
                (
                    Arc::new(buffer),
                    false,
                    false,
                    copied,
                    copied,
                    None,
                    host_pointer_import_fallback_reason,
                    false,
                )
            }
        }
    };
    let luma_bytes = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| "NV12 dimensions overflow addressable storage".to_owned())?;
    let output_bytes = luma_bytes
        .checked_add(luma_bytes / 2)
        .ok_or_else(|| "NV12 output size overflow".to_owned())?;
    if !output_bytes.is_multiple_of(4) {
        return Err("NV12 output size is not aligned to 32-bit storage words".into());
    }
    let output_size = output_bytes as u64;
    let output_usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC;
    let (output_buffer, native_output, output_export_fallback_reason) =
        match create_exportable_dmabuf_buffer(Arc::clone(&device), output_size, output_usage) {
            Ok(buffer) => (Arc::new(buffer), true, None),
            Err(export_error) => (
                Arc::new(create_owned_buffer(
                    Arc::clone(&device),
                    output_size,
                    output_usage,
                    vk::MemoryPropertyFlags::empty(),
                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                )?),
                false,
                Some(export_error),
            ),
        };
    let readback_buffer = if native_output {
        None
    } else {
        Some(create_owned_buffer(
            Arc::clone(&device),
            output_size,
            vk::BufferUsageFlags::TRANSFER_DST,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            vk::MemoryPropertyFlags::empty(),
        )?)
    };
    let parameters_buffer = create_owned_buffer(
        Arc::clone(&device),
        32,
        vk::BufferUsageFlags::UNIFORM_BUFFER,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        vk::MemoryPropertyFlags::empty(),
    )?;
    let shader_row_stride = if input_is_foreign || input_is_host_pointer {
        source_row_stride
    } else {
        visible_row_bytes
    };
    let shader_source_offset = if input_is_foreign {
        source_offset
    } else if input_is_host_pointer {
        host_pointer_source_offset.unwrap_or_default()
    } else {
        0
    };
    let parameters = [
        width,
        height,
        u32::try_from(shader_row_stride / 4)
            .map_err(|_| "packed DMA-BUF row stride exceeds Vulkan shader limits".to_owned())?,
        u32::from(pixel_format == PixelFormat::Bgra8),
        u32::try_from(shader_source_offset / 4)
            .map_err(|_| "packed DMA-BUF offset exceeds Vulkan shader limits".to_owned())?,
        0,
        0,
        0,
    ];
    let mapped = unsafe {
        device
            .device
            .map_memory(parameters_buffer.memory, 0, 32, vk::MemoryMapFlags::empty())
    }
    .map_err(|error| format!("Vulkan parameters map failed: {error:?}"))?;
    // SAFETY: the mapped allocation is 16 bytes, coherent, and `parameters`
    // is exactly eight native-endian u32 values used by the shader.
    unsafe {
        std::ptr::copy_nonoverlapping(parameters.as_ptr().cast::<u8>(), mapped.cast::<u8>(), 32);
        device.device.unmap_memory(parameters_buffer.memory);
    }

    let pool_sizes = [
        vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::STORAGE_BUFFER)
            .descriptor_count(2),
        vk::DescriptorPoolSize::default()
            .ty(vk::DescriptorType::UNIFORM_BUFFER)
            .descriptor_count(1),
    ];
    let descriptor_pool_info = vk::DescriptorPoolCreateInfo::default()
        .max_sets(1)
        .pool_sizes(&pool_sizes);
    let descriptor_pool = unsafe {
        device
            .device
            .create_descriptor_pool(&descriptor_pool_info, None)
    }
    .map_err(|error| format!("Vulkan descriptor pool creation failed: {error:?}"))?;
    frame_resources.descriptor_pool = descriptor_pool;
    let set_layouts = [compute_pipeline.descriptor_set_layout];
    let descriptor_set_info = vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(descriptor_pool)
        .set_layouts(&set_layouts);
    let descriptor_set =
        match unsafe { device.device.allocate_descriptor_sets(&descriptor_set_info) } {
            Ok(sets) => sets[0],
            Err(error) => {
                return Err(format!(
                    "Vulkan descriptor set allocation failed: {error:?}"
                ));
            }
        };
    let input_info = [vk::DescriptorBufferInfo::default()
        .buffer(input_buffer.buffer)
        .offset(0)
        .range(input_buffer.size)];
    let output_info = [vk::DescriptorBufferInfo::default()
        .buffer(output_buffer.buffer)
        .offset(0)
        .range(output_size)];
    let parameters_info = [vk::DescriptorBufferInfo::default()
        .buffer(parameters_buffer.buffer)
        .offset(0)
        .range(32)];
    let writes = [
        vk::WriteDescriptorSet::default()
            .dst_set(descriptor_set)
            .dst_binding(0)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .buffer_info(&input_info),
        vk::WriteDescriptorSet::default()
            .dst_set(descriptor_set)
            .dst_binding(1)
            .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
            .buffer_info(&output_info),
        vk::WriteDescriptorSet::default()
            .dst_set(descriptor_set)
            .dst_binding(2)
            .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
            .buffer_info(&parameters_info),
    ];
    unsafe { device.device.update_descriptor_sets(&writes, &[]) };

    let command_pool = unsafe {
        device.device.create_command_pool(
            &vk::CommandPoolCreateInfo::default()
                .queue_family_index(device.queue_family_index)
                .flags(vk::CommandPoolCreateFlags::TRANSIENT),
            None,
        )
    }
    .map_err(|error| format!("Vulkan command pool creation failed: {error:?}"))?;
    frame_resources.command_pool = command_pool;
    let command_buffers = unsafe {
        device.device.allocate_command_buffers(
            &vk::CommandBufferAllocateInfo::default()
                .command_pool(command_pool)
                .level(vk::CommandBufferLevel::PRIMARY)
                .command_buffer_count(1),
        )
    }
    .map_err(|error| format!("Vulkan command buffer allocation failed: {error:?}"))?;
    let fence = unsafe {
        device
            .device
            .create_fence(&vk::FenceCreateInfo::default(), None)
    }
    .map_err(|error| format!("Vulkan compute fence creation failed: {error:?}"))?;
    frame_resources.fence = fence;
    let command_buffer = command_buffers[0];
    unsafe {
        device.device.begin_command_buffer(
            command_buffer,
            &vk::CommandBufferBeginInfo::default()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
        )
    }
    .map_err(|error| format!("Vulkan compute command begin failed: {error:?}"))?;

    let acquire_input = [vk::BufferMemoryBarrier::default()
        .src_access_mask(if input_is_foreign {
            vk::AccessFlags::empty()
        } else {
            vk::AccessFlags::HOST_WRITE
        })
        .dst_access_mask(vk::AccessFlags::SHADER_READ)
        .src_queue_family_index(if input_is_foreign {
            vk::QUEUE_FAMILY_FOREIGN_EXT
        } else {
            vk::QUEUE_FAMILY_IGNORED
        })
        .dst_queue_family_index(if input_is_foreign {
            device.queue_family_index
        } else {
            vk::QUEUE_FAMILY_IGNORED
        })
        .buffer(input_buffer.buffer)
        .offset(0)
        .size(input_buffer.size)];
    unsafe {
        device.device.cmd_pipeline_barrier(
            command_buffer,
            if input_is_foreign {
                vk::PipelineStageFlags::TOP_OF_PIPE
            } else {
                vk::PipelineStageFlags::HOST
            },
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::DependencyFlags::empty(),
            &[],
            &acquire_input,
            &[],
        );
        device.device.cmd_bind_pipeline(
            command_buffer,
            vk::PipelineBindPoint::COMPUTE,
            compute_pipeline.pipeline,
        );
        device.device.cmd_bind_descriptor_sets(
            command_buffer,
            vk::PipelineBindPoint::COMPUTE,
            compute_pipeline.pipeline_layout,
            0,
            &[descriptor_set],
            &[],
        );
        device.device.cmd_dispatch(
            command_buffer,
            (width / 4).div_ceil(16),
            height.div_ceil(8),
            1,
        );
    }
    let release_input = [vk::BufferMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::SHADER_READ)
        .dst_access_mask(vk::AccessFlags::empty())
        .src_queue_family_index(if input_is_foreign {
            device.queue_family_index
        } else {
            vk::QUEUE_FAMILY_IGNORED
        })
        .dst_queue_family_index(if input_is_foreign {
            vk::QUEUE_FAMILY_FOREIGN_EXT
        } else {
            vk::QUEUE_FAMILY_IGNORED
        })
        .buffer(input_buffer.buffer)
        .offset(0)
        .size(input_buffer.size)];
    unsafe {
        if native_output {
            let release_output = [vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::empty())
                .src_queue_family_index(device.queue_family_index)
                .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                .buffer(output_buffer.buffer)
                .offset(0)
                .size(output_size)];
            let mut release_barriers = Vec::with_capacity(2);
            if input_is_foreign {
                release_barriers.push(release_input[0]);
            }
            release_barriers.push(release_output[0]);
            device.device.cmd_pipeline_barrier(
                command_buffer,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &release_barriers,
                &[],
            );
        } else {
            let output_to_transfer = [vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::SHADER_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(output_buffer.buffer)
                .offset(0)
                .size(output_size)];
            let mut transfer_barriers = Vec::with_capacity(2);
            if input_is_foreign {
                transfer_barriers.push(release_input[0]);
            }
            transfer_barriers.push(output_to_transfer[0]);
            device.device.cmd_pipeline_barrier(
                command_buffer,
                vk::PipelineStageFlags::COMPUTE_SHADER,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &transfer_barriers,
                &[],
            );
            let readback_buffer = readback_buffer
                .as_ref()
                .expect("the CPU readback buffer exists for a non-native output");
            device.device.cmd_copy_buffer(
                command_buffer,
                output_buffer.buffer,
                readback_buffer.buffer,
                &[vk::BufferCopy::default().size(output_size)],
            );
            let readback_to_host = [vk::BufferMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .dst_access_mask(vk::AccessFlags::HOST_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .buffer(readback_buffer.buffer)
                .offset(0)
                .size(output_size)];
            device.device.cmd_pipeline_barrier(
                command_buffer,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &[],
                &readback_to_host,
                &[],
            );
        }
        device
            .device
            .end_command_buffer(command_buffer)
            .map_err(|error| format!("Vulkan compute command end failed: {error:?}"))?;
    }
    let wait_semaphores = if input_sync_semaphore == vk::Semaphore::null() {
        Vec::new()
    } else {
        vec![input_sync_semaphore]
    };
    let wait_stages = vec![vk::PipelineStageFlags::COMPUTE_SHADER; wait_semaphores.len()];
    let command_buffers = [command_buffer];
    let submit_info = vk::SubmitInfo::default()
        .wait_semaphores(&wait_semaphores)
        .wait_dst_stage_mask(&wait_stages)
        .command_buffers(&command_buffers);
    let queue_guard = device
        .queue_submit_lock
        .lock()
        .map_err(|_| "Vulkan queue submission lock was poisoned".to_owned())?;
    let submit_result = unsafe {
        device
            .device
            .queue_submit(device.queue, &[submit_info], frame_resources.fence)
    };
    drop(queue_guard);
    submit_result.map_err(|error| format!("Vulkan DMA-BUF compute submit failed: {error:?}"))?;
    if let Err(error) = unsafe {
        device
            .device
            .wait_for_fences(&[frame_resources.fence], true, 5_000_000_000)
    } {
        // A timed-out fence does not mean the queue stopped using the imported
        // DMA-BUF or the transient buffers. Drain the queue before normal RAII
        // cleanup. If the driver cannot confirm idleness (usually device loss),
        // intentionally leak the in-flight resources and a cloned source lease
        // rather than returning the PipeWire/V4L2 buffer while Vulkan may read
        // it. This branch is only reachable after a successful queue submit.
        device.queue_quarantined.store(true, Ordering::Release);
        let in_flight = (
            input_buffer,
            output_buffer,
            readback_buffer,
            parameters_buffer,
            frame_resources,
            source_frame.clone(),
        );
        quarantine_until_queue_idle(Arc::clone(&device), in_flight);
        return Err(format!(
            "Vulkan DMA-BUF compute wait failed: {error:?}; device quarantined until the submitted work is idle"
        ));
    }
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
        colorimetry: if pixel_format == PixelFormat::Bgra8 {
            Colorimetry {
                primaries: ColorPrimaries::Bt709,
                transfer: TransferFunction::Srgb,
                matrix: MatrixCoefficients::Bt709,
                range: ColorRange::Limited,
            }
        } else {
            source_format.colorimetry
        },
        bit_depth: 8,
    };
    let output_metadata = VideoFrameMetadata {
        sequence: source_metadata.sequence,
        timestamp_ns: source_metadata.timestamp_ns,
        clock_domain: source_metadata.clock_domain,
        format: output_format,
    };
    let output_frame = if native_output {
        if output_buffer.dmabuf_fd.is_none() {
            return Err("Vulkan marked an output native without an exported DMA-BUF".into());
        }
        VideoFrame::from_native(
            output_metadata,
            Arc::new(LinuxVulkanDmaBufVideoFrame {
                buffer: output_buffer,
                pixel_format: PixelFormat::Nv12,
                width,
                height,
                visible_bytes: output_bytes,
                device_identity: device.device_name.clone(),
            }),
        )
        .map_err(|error| format!("Vulkan DMA-BUF produced invalid native NV12: {error}"))?
    } else {
        let readback_buffer = readback_buffer
            .as_ref()
            .expect("the CPU readback buffer exists for a non-native output");
        let mapped = unsafe {
            device.device.map_memory(
                readback_buffer.memory,
                0,
                output_size,
                vk::MemoryMapFlags::empty(),
            )
        }
        .map_err(|error| format!("Vulkan DMA-BUF readback map failed: {error:?}"))?;
        // SAFETY: the staging allocation is host-coherent and the Vulkan fence
        // completed before this mapping, so the byte range is ready to read.
        let output = unsafe {
            let bytes = std::slice::from_raw_parts(mapped.cast::<u8>(), output_bytes);
            Arc::<[u8]>::from(bytes)
        };
        unsafe { device.device.unmap_memory(readback_buffer.memory) };
        VideoFrame::from_cpu(output_metadata, output)
            .map_err(|error| format!("Vulkan DMA-BUF produced invalid NV12: {error}"))?
    };
    drop(frame_resources);
    Ok(LinuxVulkanVideoProcessSubmission {
        frame: output_frame,
        metrics: LinuxVulkanVideoProcessorMetrics {
            adapter_name: device.device_name.clone(),
            adapter_driver: format!("Vulkan driver version {}", device_driver_version(&device)),
            adapter_backend: if input_is_foreign {
                "Vulkan DMA-BUF external memory".into()
            } else if input_is_host_pointer {
                "Vulkan imported Portal host allocation with DMA-BUF output".into()
            } else {
                "Vulkan host upload with DMA-BUF output".into()
            },
            frames_processed: 1,
            source_bytes_read: if input_is_foreign || input_is_host_pointer {
                0
            } else {
                (visible_row_bytes * height as usize) as u64
            },
            dma_buf_source_bytes_read: if input_is_foreign {
                (visible_row_bytes * height as usize) as u64
            } else {
                0
            },
            host_pointer_source_bytes_read: if input_is_host_pointer {
                (visible_row_bytes * height as usize) as u64
            } else {
                0
            },
            row_pack_bytes_copied: input_row_pack_bytes,
            upload_bytes: input_upload_bytes,
            host_pointer_import_fallback_reason,
            host_pointer_import_cache_hit,
            readback_bytes: if native_output { 0 } else { output_size },
            native_output,
            output_export_fallback_reason,
            input_processing_fallback_reason: None,
            compute_dispatches: 1,
        },
    })
}

fn device_driver_version(device: &VulkanDmaBufDevice) -> u32 {
    unsafe {
        device
            .context
            .instance
            .get_physical_device_properties(device.physical_device)
            .driver_version
    }
}

pub fn release_after_queue_idle<R, E>(
    wait_idle: impl FnOnce() -> Result<(), E>,
    in_flight: R,
) -> Result<(), (E, R)> {
    match wait_idle() {
        Ok(()) => {
            drop(in_flight);
            Ok(())
        }
        Err(error) => Err((error, in_flight)),
    }
}

fn quarantine_until_queue_idle<R>(device: Arc<VulkanDmaBufDevice>, in_flight: R)
where
    R: Send + 'static,
{
    let resources = Arc::new(Mutex::new(Some(in_flight)));
    let worker_resources = Arc::clone(&resources);
    let worker_device = Arc::clone(&device);
    let spawned = thread::Builder::new()
        .name("vulkan-dmabuf-reaper".into())
        .spawn(move || {
            loop {
                let Some(in_flight) = worker_resources
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()
                else {
                    return;
                };
                match release_after_queue_idle(
                    || unsafe { worker_device.device.queue_wait_idle(worker_device.queue) },
                    in_flight,
                ) {
                    Ok(()) => {
                        worker_device
                            .queue_quarantined
                            .store(false, Ordering::Release);
                        return;
                    }
                    Err((_error, in_flight)) => {
                        *worker_resources
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(in_flight);
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        });
    if spawned.is_err() {
        // Thread creation failure must not drop resources still referenced by
        // the GPU. This emergency path retains one bounded tuple until process
        // exit; the normal path reaps it after queue idle is confirmed.
        std::mem::forget(resources);
    }
}

#[cfg(feature = "test-fault-injection")]
pub mod test_support {
    pub use super::release_after_queue_idle;
}
