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

use ash::{Entry, vk};
use superiorteams_media_application::ports::gpu_video::NativeFrameImportPort;
use superiorteams_media_application::ports::gpu_video::NativeFrameProcessingPort;
use superiorteams_media_core::frame::{
    PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};

use super::vulkan_video_processor::{
    LinuxVulkanVideoProcessSubmission, LinuxVulkanVideoProcessorMetrics,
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
    source_offset_words: u32,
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

    let input_index = parameters.source_offset_words + row * parameters.words_per_row + group_x * 2u;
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
        if metadata.format.pixel_format != PixelFormat::Yuyv {
            return Err(format!(
                "Vulkan DMA-BUF compute currently requires YUYV, got {:?}",
                metadata.format.pixel_format
            ));
        }
        if metadata.format.planes.len() != 1 {
            return Err("Vulkan DMA-BUF YUYV compute requires one source plane".into());
        }
        let descriptors = dma_buf_descriptors(frame)?;
        if descriptors.len() != 1 {
            return Err("Vulkan DMA-BUF YUYV compute requires one exported DMA-BUF plane".into());
        }
        let devices = self
            .devices
            .get_or_init(VulkanDmaBufDevice::open_all)
            .as_ref()
            .map_err(Clone::clone)?;
        let mut failures = Vec::new();
        for device in devices {
            match process_yuyv_dma_buf_on_device(Arc::clone(device), frame, descriptors[0]) {
                Ok(submission) => {
                    return Ok(submission);
                }
                Err(error) => failures.push(format!("{}: {error}", device.device_name)),
            }
        }
        Err(format!(
            "no Vulkan device could process the YUYV DMA-BUF directly: {}",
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
    compute_pipeline: Result<VulkanDmaBufComputePipeline, String>,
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
                compute_pipeline,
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
            self.device.destroy_device(None);
        }
    }
}

struct VulkanDmaBufBuffer {
    device: Arc<VulkanDmaBufDevice>,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    size: vk::DeviceSize,
}

impl Drop for VulkanDmaBufBuffer {
    fn drop(&mut self) {
        unsafe {
            self.device.device.destroy_buffer(self.buffer, None);
            self.device.device.free_memory(self.memory, None);
        }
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
    })
}

fn import_dmabuf_as_storage_buffer(
    device: Arc<VulkanDmaBufDevice>,
    descriptor: LinuxDmaBufPlaneDescriptor<'_>,
) -> Result<VulkanDmaBufBuffer, String> {
    if descriptor.fd() < 0 || descriptor.row_stride() == 0 {
        return Err("DMA-BUF descriptor has an invalid fd or row stride".into());
    }
    let end = descriptor
        .offset()
        .checked_add(descriptor.size())
        .ok_or_else(|| "DMA-BUF descriptor range overflows".to_owned())?;
    if end == 0 || !end.is_multiple_of(4) || !descriptor.offset().is_multiple_of(4) {
        return Err("YUYV DMA-BUF offset and extent must be four-byte aligned".into());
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
            descriptor.fd(),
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
    let duplicate = match duplicate_cloexec(descriptor.fd()) {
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

fn process_yuyv_dma_buf_on_device(
    device: Arc<VulkanDmaBufDevice>,
    source_frame: &VideoFrame,
    descriptor: LinuxDmaBufPlaneDescriptor<'_>,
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
    if width == 0 || height == 0 || !width.is_multiple_of(4) || !height.is_multiple_of(2) {
        return Err(format!(
            "DMA-BUF YUYV compute requires width divisible by 4 and even height, got {width}x{height}"
        ));
    }
    let visible_row_bytes = (width as usize)
        .checked_mul(2)
        .ok_or_else(|| "YUYV row byte count overflow".to_owned())?;
    let required_source_bytes = descriptor
        .row_stride()
        .checked_mul(height as usize)
        .ok_or_else(|| "YUYV DMA-BUF source range overflow".to_owned())?;
    if descriptor.row_stride() < visible_row_bytes
        || descriptor.row_stride() != source_format.planes[0].row_stride
        || !descriptor.row_stride().is_multiple_of(4)
        || descriptor.size() < required_source_bytes
    {
        return Err(format!(
            "YUYV DMA-BUF layout is incompatible with direct compute: stride={}, minimum={visible_row_bytes}, size={}, required={required_source_bytes}",
            descriptor.row_stride(),
            descriptor.size()
        ));
    }
    if !device.has_foreign_queue_family {
        return Err("Vulkan device does not advertise VK_EXT_queue_family_foreign".into());
    }
    if descriptor.modifier() != 0 {
        return Err(format!(
            "direct YUYV storage-buffer compute requires linear DMA-BUF modifier 0, got {:#018x}",
            descriptor.modifier()
        ));
    }
    let compute_pipeline = device.compute_pipeline.as_ref().map_err(Clone::clone)?;
    let input_sync_semaphore = import_dmabuf_acquire_semaphore(&device, descriptor.fd())?;
    let mut frame_resources = VulkanDmaBufFrameResources {
        device: Arc::clone(&device),
        command_pool: vk::CommandPool::null(),
        descriptor_pool: vk::DescriptorPool::null(),
        fence: vk::Fence::null(),
        input_sync_semaphore,
    };
    let input_buffer = import_dmabuf_as_storage_buffer(Arc::clone(&device), descriptor)?;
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
    let output_buffer = create_owned_buffer(
        Arc::clone(&device),
        output_size,
        vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC,
        vk::MemoryPropertyFlags::empty(),
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let readback_buffer = create_owned_buffer(
        Arc::clone(&device),
        output_size,
        vk::BufferUsageFlags::TRANSFER_DST,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        vk::MemoryPropertyFlags::empty(),
    )?;
    let parameters_buffer = create_owned_buffer(
        Arc::clone(&device),
        16,
        vk::BufferUsageFlags::UNIFORM_BUFFER,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        vk::MemoryPropertyFlags::empty(),
    )?;
    let parameters = [
        width,
        height,
        u32::try_from(descriptor.row_stride() / 4)
            .map_err(|_| "YUYV DMA-BUF row stride exceeds Vulkan shader limits".to_owned())?,
        u32::try_from(descriptor.offset() / 4)
            .map_err(|_| "YUYV DMA-BUF offset exceeds Vulkan shader limits".to_owned())?,
    ];
    let mapped = unsafe {
        device
            .device
            .map_memory(parameters_buffer.memory, 0, 16, vk::MemoryMapFlags::empty())
    }
    .map_err(|error| format!("Vulkan parameters map failed: {error:?}"))?;
    // SAFETY: the mapped allocation is 16 bytes, coherent, and `parameters`
    // is exactly four native-endian u32 values used by the shader.
    unsafe {
        std::ptr::copy_nonoverlapping(parameters.as_ptr().cast::<u8>(), mapped.cast::<u8>(), 16);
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
        .range(16)];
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
        .src_access_mask(vk::AccessFlags::empty())
        .dst_access_mask(vk::AccessFlags::SHADER_READ)
        .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
        .dst_queue_family_index(device.queue_family_index)
        .buffer(input_buffer.buffer)
        .offset(0)
        .size(input_buffer.size)];
    unsafe {
        device.device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::TOP_OF_PIPE,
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
        .src_queue_family_index(device.queue_family_index)
        .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
        .buffer(input_buffer.buffer)
        .offset(0)
        .size(input_buffer.size)];
    let output_to_transfer = [vk::BufferMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::SHADER_WRITE)
        .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .buffer(output_buffer.buffer)
        .offset(0)
        .size(output_size)];
    unsafe {
        device.device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &release_input,
            &[],
        );
        device.device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::COMPUTE_SHADER,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &output_to_transfer,
            &[],
        );
        device.device.cmd_copy_buffer(
            command_buffer,
            output_buffer.buffer,
            readback_buffer.buffer,
            &[vk::BufferCopy::default().size(output_size)],
        );
    }
    let readback_to_host = [vk::BufferMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
        .dst_access_mask(vk::AccessFlags::HOST_READ)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .buffer(readback_buffer.buffer)
        .offset(0)
        .size(output_size)];
    unsafe {
        device.device.cmd_pipeline_barrier(
            command_buffer,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::HOST,
            vk::DependencyFlags::empty(),
            &[],
            &readback_to_host,
            &[],
        );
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
        colorimetry: source_format.colorimetry,
        bit_depth: 8,
    };
    let output_frame = VideoFrame::from_cpu(
        VideoFrameMetadata {
            sequence: source_metadata.sequence,
            timestamp_ns: source_metadata.timestamp_ns,
            clock_domain: source_metadata.clock_domain,
            format: output_format,
        },
        output,
    )
    .map_err(|error| format!("Vulkan DMA-BUF produced invalid NV12: {error}"))?;
    drop(frame_resources);
    Ok(LinuxVulkanVideoProcessSubmission {
        frame: output_frame,
        metrics: LinuxVulkanVideoProcessorMetrics {
            adapter_name: device.device_name.clone(),
            adapter_driver: format!("Vulkan driver version {}", device_driver_version(&device)),
            adapter_backend: "Vulkan DMA-BUF external memory".into(),
            frames_processed: 1,
            source_bytes_read: 0,
            dma_buf_source_bytes_read: (descriptor.row_stride() * height as usize) as u64,
            row_pack_bytes_copied: 0,
            upload_bytes: 0,
            readback_bytes: output_size,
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
