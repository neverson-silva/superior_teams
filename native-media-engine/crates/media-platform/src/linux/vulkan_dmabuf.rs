use std::{
    collections::HashSet,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

use ash::{Entry, vk};
use superiorteams_media_application::ports::gpu_video::NativeFrameImportPort;
use superiorteams_media_core::frame::{PixelFormat, VideoFrame};

use super::{
    LinuxPipeWireNativeVideoFrame, LinuxPortalNativeVideoFrame, LinuxV4l2NativeVideoFrame,
    screencast::LinuxDmaBufPlaneDescriptor,
};

/// Linux importer adapter for the existing hexagonal video import port.
#[derive(Clone, Default)]
pub struct LinuxVulkanDmaBufImporter {
    devices: Arc<OnceLock<Result<Vec<Arc<VulkanDmaBufDevice>>, String>>>,
    preferred_device_index: Arc<AtomicUsize>,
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
    device_name: String,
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
                ash::ext::image_drm_format_modifier::NAME,
            ];
            if !required
                .iter()
                .all(|required| extension_names.contains(required))
            {
                continue;
            }
            let queue_families = unsafe {
                context
                    .instance
                    .get_physical_device_queue_family_properties(physical_device)
            };
            let Some((queue_family_index, _)) =
                queue_families.iter().enumerate().find(|(_, family)| {
                    family.queue_count > 0 && family.queue_flags.contains(vk::QueueFlags::GRAPHICS)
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
            let enabled_extensions = [
                ash::khr::external_memory_fd::NAME.as_ptr(),
                ash::ext::external_memory_dma_buf::NAME.as_ptr(),
                ash::ext::image_drm_format_modifier::NAME.as_ptr(),
            ];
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
            let device_name = properties
                .device_name_as_c_str()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "unnamed Vulkan device".into());
            devices.push(Arc::new(Self {
                context: Arc::clone(&context),
                physical_device,
                device,
                queue,
                device_name,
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
            self.device.destroy_device(None);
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
