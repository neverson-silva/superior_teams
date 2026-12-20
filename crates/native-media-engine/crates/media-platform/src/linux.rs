use std::{
    cell::{Cell, RefCell},
    env, fs,
    path::PathBuf,
    process::{Command, Output, Stdio},
    rc::Rc,
    sync::Once,
    thread,
    time::{Duration, Instant},
};

use crate::linux_model::{
    AudioProbe, CameraProbe, CompositorProbe, GpuProbe, LinuxRuntimeSnapshot, PipeWireNode,
    PipeWireServerIdentity, PortalBackend, PortalBackendCandidate, Probe, build_report,
    classify_linux_compositor, select_screencast_portal_backend,
};
use pipewire as pw;
use superiorteams_media_core::audio::{AudioDirection, AudioEndpoint};
use superiorteams_media_core::capability::{
    CapabilityRecord, CapabilityReport, EvidenceLevel, ResourceKind,
};
use v4l::{Device as V4lDevice, capability::Flags as V4lFlags, video::Capture as _};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};
use zbus::blocking::{Connection as BusConnection, Proxy};

static PIPEWIRE_INIT: Once = Once::new();

mod audio_capture;
mod audio_playback;
mod ffmpeg_h264;
#[cfg(feature = "test-fault-injection")]
pub use ffmpeg_h264::test_support as ffmpeg_h264_test_support;
mod permissions;
mod screencast;
mod v4l2_capture;
mod video_capture;
mod video_codec;
mod vulkan_dmabuf;
mod vulkan_video_processor;
pub use audio_capture::{
    LinuxPipeWireAudioBlock, LinuxPipeWireAudioCapture, LinuxPipeWireAudioMetrics,
    PipeWireGraphTime, PipeWireTimestampSource, capture_pipewire_audio,
    capture_pipewire_system_audio, resolve_pipewire_audio_timestamp,
    resolve_pipewire_capture_timestamp, resolve_pipewire_timestamp,
    resolve_pipewire_timestamp_with_clock,
};
pub(crate) use audio_playback::tone_profile;
pub use audio_playback::{
    LinuxPipeWireAudioPlayback, LinuxPipeWireAudioPlaybackBuffer, LinuxPipeWireAudioPlaybackConfig,
    LinuxPipeWireAudioPlaybackConfigError, LinuxPipeWireAudioPlaybackMetrics,
    PipeWireAudioPlaybackSubmitError,
};
#[cfg(feature = "test-fault-injection")]
pub use permissions::test_support as permission_test_support;
pub use permissions::{
    LinuxCameraAccessGrant, LinuxCameraPermissionOutcome, LinuxCameraPermissionRequest,
    LinuxMicrophonePermissionDecision, request_camera_access,
};
#[cfg(feature = "test-fault-injection")]
pub use screencast::test_support as screencast_test_support;
pub use screencast::{
    LinuxDmaBufPlaneDescriptor, LinuxPortalNativeVideoFrame, LinuxPortalScreenCaptureRequest,
    LinuxPortalScreenCaptureSession, LinuxPortalSourceKind, LinuxPortalSourceSelection,
    LinuxScreenCaptureError, LinuxScreenCaptureMetrics, LinuxScreenCaptureResult,
    LinuxScreenCaptureSource, PipeWireBufferDataCounts, PipeWireMemoryType,
    PipeWireVideoFrameError, capture_portal_screencast,
    capture_portal_screencast_with_wayland_parent, capture_portal_window_screencast,
    classify_pipewire_memory_type, copy_pipewire_packed_video_frame, start_portal_screen_capture,
};
#[cfg(feature = "test-fault-injection")]
pub use v4l2_capture::test_support as v4l2_test_support;
pub use v4l2_capture::{
    LinuxCameraDeviceAccess, LinuxCameraDeviceInfo, LinuxV4l2Capture, LinuxV4l2CaptureError,
    LinuxV4l2CaptureMetrics, LinuxV4l2CaptureModeRequest, LinuxV4l2FailureClass,
    LinuxV4l2NativeVideoFrame, LinuxV4l2NegotiatedMode, classify_linux_v4l2_failure,
    discover_v4l2_cameras, linux_v4l2_colorimetry, linux_v4l2_multiplanar_video_format,
    linux_v4l2_video_format, preferred_linux_v4l2_fourcc,
};
#[cfg(feature = "test-fault-injection")]
pub use video_capture::test_support as video_capture_test_support;
pub use video_capture::{
    LinuxPipeWireNativeVideoFrame, LinuxPipeWireVideoCaptureMetrics,
    LinuxPipeWireVideoCaptureResult, LinuxPipeWireVideoFrameFailureStage,
    LinuxPortalCameraCaptureRequest, capture_pipewire_video,
    capture_pipewire_video_with_camera_access, copy_pipewire_video_frame,
};
pub use video_codec::{
    LinuxVideoCodecBackend, LinuxVideoCodecMetrics, LinuxVideoDecoder, LinuxVideoDecoderMetrics,
    LinuxVideoDecoderRequest, LinuxVideoEncoder, LinuxVideoEncoderError, LinuxVideoEncoderRequest,
};
pub use vulkan_dmabuf::LinuxVulkanDmaBufImage;
pub use vulkan_dmabuf::LinuxVulkanDmaBufImporter;
pub(super) use vulkan_dmabuf::LinuxVulkanDmaBufVideoFrame;
#[cfg(feature = "test-fault-injection")]
pub use vulkan_dmabuf::test_support as vulkan_dmabuf_test_support;
#[cfg(feature = "test-fault-injection")]
pub use vulkan_video_processor::test_support as vulkan_video_test_support;
pub use vulkan_video_processor::{
    LinuxVulkanCompositionMetrics, LinuxVulkanCompositionRect, LinuxVulkanCompositionSubmission,
    LinuxVulkanCompositionTile, LinuxVulkanVideoProcessRequest, LinuxVulkanVideoProcessSubmission,
    LinuxVulkanVideoProcessor, LinuxVulkanVideoProcessorMetrics,
};

#[derive(Default)]
struct WaylandRegistryState;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for WaylandRegistryState {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _connection: &Connection,
        _queue: &QueueHandle<Self>,
    ) {
    }
}

pub(super) fn collect_host_report() -> CapabilityReport {
    let (wayland_connection, wayland_protocols) = probe_wayland();
    let desktop_hint = super::linux_desktop_hint(env::var("XDG_CURRENT_DESKTOP").ok().as_deref());
    let (portal_service, portal_screencast_interface, portal_screencast_backend, compositor_probe) =
        probe_session_bus(&wayland_protocols);
    let (pipewire_server, pipewire_server_identity, discovered_pipewire_nodes, pipewire_stream) =
        probe_pipewire();
    let pipewire_nodes = discovered_pipewire_nodes
        .iter()
        .map(|discovered| discovered.node.clone())
        .collect::<Vec<_>>();
    let audio_nodes_available = pipewire_nodes
        .iter()
        .any(|node| node.media_class == "Audio/Source" || node.media_class == "Audio/Sink");
    let alsa_hardware_cards = probe_alsa_hardware_cards();
    let jack_server = probe_jack_server();
    let (camera_inventory, cameras) = probe_v4l2_cameras();
    let gpus = probe_vulkan_gpus();

    let alsa_card_available = matches!(
        &alsa_hardware_cards,
        Probe::Connected(cards) if !cards.is_empty()
    );
    let selected_audio_backend = super::select_linux_audio_backend(
        audio_nodes_available,
        matches!(&jack_server, Probe::Connected(())),
        alsa_card_available,
    );
    let audio_server = match selected_audio_backend {
        Some(backend) => Probe::Connected(backend),
        None => match &pipewire_server {
            Probe::Failed(reason) => Probe::Failed(reason.clone()),
            Probe::Unavailable(reason) => Probe::Unavailable(reason.clone()),
            _ => Probe::Unavailable("PipeWire has no visible audio source or sink".into()),
        },
    };

    let snapshot = LinuxRuntimeSnapshot {
        wayland_connection,
        desktop_hint,
        environment_hints: [
            "XDG_CURRENT_DESKTOP",
            "XDG_SESSION_TYPE",
            "WAYLAND_DISPLAY",
            "WAYLAND_SOCKET",
        ]
        .into_iter()
        .filter_map(|key| {
            env::var_os(key).map(|value| {
                let value = if key == "WAYLAND_SOCKET" {
                    "set".to_owned()
                } else {
                    value.to_string_lossy().into_owned()
                };
                (key.to_owned(), value)
            })
        })
        .collect(),
        compositor_probe,
        wayland_protocols,
        portal_service,
        portal_screencast_interface,
        portal_screencast_backend,
        pipewire_server: pipewire_server.clone(),
        pipewire_server_identity,
        pipewire_nodes,
        pipewire_stream,
        audio: AudioProbe {
            server: audio_server,
            input_stream: Probe::NotAttempted,
            output_stream: Probe::NotAttempted,
            system_audio_stream: Probe::NotAttempted,
            alsa_hardware_cards,
            jack_server,
        },
        camera_inventory,
        cameras,
        gpus,
        ..Default::default()
    };

    let mut report = build_report(&snapshot, env::consts::ARCH);
    report.os_version = kernel_release();
    add_unprobed_capabilities(&mut report);
    report
}

fn probe_alsa_hardware_cards() -> Probe<Vec<String>> {
    let mut cards = Vec::new();
    for card in alsa::card::Iter::new() {
        match card {
            Ok(card) => {
                let index = card.get_index();
                let name = card
                    .get_name()
                    .unwrap_or_else(|_| format!("ALSA card {index}"));
                cards.push(format!("hw:{index}:{name}"));
            }
            Err(error) => {
                return Probe::Failed(format!("ALSA card enumeration failed: {error}"));
            }
        }
    }
    if cards.is_empty() {
        Probe::Unavailable("ALSA found no hardware cards".into())
    } else {
        Probe::Connected(cards)
    }
}

fn probe_jack_server() -> Probe<()> {
    match jack::Client::new(
        "SuperiorTeams Native Media Engine capability probe",
        jack::ClientOptions::NO_START_SERVER,
    ) {
        Ok((client, _status)) => {
            drop(client);
            Probe::Connected(())
        }
        Err(error) => Probe::Unavailable(format!("JACK server unavailable: {error:?}")),
    }
}

fn probe_vulkan_gpus() -> Vec<GpuProbe> {
    use ash::{Entry, vk};
    use std::ffi::{CStr, CString};

    let entry = match unsafe { Entry::load() } {
        Ok(entry) => entry,
        Err(error) => {
            return vec![gpu_probe_failure(
                Probe::Failed(format!("Vulkan loader could not be loaded: {error}")),
                Probe::NotAttempted,
            )];
        }
    };
    let app_name = CString::new("SuperiorTeams Native Media Engine").expect("valid static name");
    let app_info = vk::ApplicationInfo::default()
        .application_name(&app_name)
        .engine_name(&app_name)
        .api_version(vk::API_VERSION_1_0);
    let instance_info = vk::InstanceCreateInfo::default().application_info(&app_info);
    let instance = match unsafe { entry.create_instance(&instance_info, None) } {
        Ok(instance) => instance,
        Err(error) => {
            return vec![gpu_probe_failure(
                Probe::Connected(()),
                Probe::Failed(format!("Vulkan instance creation failed: {error}")),
            )];
        }
    };

    let result = match unsafe { instance.enumerate_physical_devices() } {
        Ok(devices) if devices.is_empty() => vec![gpu_probe_failure(
            Probe::Connected(()),
            Probe::Unavailable("Vulkan returned no physical devices".into()),
        )],
        Ok(devices) => devices
            .into_iter()
            .map(|physical_device| {
                let properties =
                    unsafe { instance.get_physical_device_properties(physical_device) };
                let vendor = super::classify_linux_vulkan_vendor(properties.vendor_id);
                let device = properties
                    .device_name_as_c_str()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| "unnamed Vulkan device".into());
                let device_type = match properties.device_type {
                    vk::PhysicalDeviceType::DISCRETE_GPU => "discrete",
                    vk::PhysicalDeviceType::INTEGRATED_GPU => "integrated",
                    vk::PhysicalDeviceType::VIRTUAL_GPU => "virtual",
                    vk::PhysicalDeviceType::CPU => "cpu",
                    _ => "other",
                };
                let vulkan_device_extensions = match unsafe {
                    instance.enumerate_device_extension_properties(physical_device)
                } {
                    Ok(extensions) => {
                        let mut names: Vec<_> = extensions
                            .into_iter()
                            .map(|extension| unsafe {
                                CStr::from_ptr(extension.extension_name.as_ptr())
                                    .to_string_lossy()
                                    .into_owned()
                            })
                            .collect();
                        names.sort_unstable();
                        Probe::Connected(names)
                    }
                    Err(error) => Probe::Failed(format!(
                        "Vulkan device extension enumeration failed: {error}"
                    )),
                };
                let logical_device_creation =
                    probe_vulkan_logical_device(&instance, physical_device);
                GpuProbe {
                    vendor: vendor.into(),
                    device,
                    device_type: device_type.into(),
                    driver_version_raw: Some(properties.driver_version),
                    api_version: Some(format!(
                        "{}.{}.{}",
                        vk::api_version_major(properties.api_version),
                        vk::api_version_minor(properties.api_version),
                        vk::api_version_patch(properties.api_version),
                    )),
                    vulkan_loader: Probe::Connected(()),
                    physical_device: Probe::Connected(()),
                    vulkan_device_extensions,
                    logical_device_created: matches!(
                        &logical_device_creation,
                        Probe::Connected(())
                    ),
                    logical_device_creation,
                    vaapi: Vec::new(),
                    nvenc: Vec::new(),
                    nvdec: Vec::new(),
                    active_in_pipeline: false,
                }
            })
            .collect(),
        Err(error) => vec![gpu_probe_failure(
            Probe::Connected(()),
            Probe::Failed(format!(
                "Vulkan physical-device enumeration failed: {error}"
            )),
        )],
    };
    unsafe { instance.destroy_instance(None) };
    result
}

pub(super) fn vulkan_hardware_device_indices() -> Result<Vec<usize>, String> {
    use ash::{Entry, vk};
    use std::ffi::CString;

    let entry = unsafe { Entry::load() }
        .map_err(|error| format!("Vulkan loader could not be loaded: {error}"))?;
    let application_name = CString::new("SuperiorTeams H.264 Vulkan Video probe")
        .expect("static Vulkan application name has no nul byte");
    let application_info = vk::ApplicationInfo::default()
        .application_name(&application_name)
        .engine_name(&application_name)
        .api_version(vk::API_VERSION_1_0);
    let instance_info = vk::InstanceCreateInfo::default().application_info(&application_info);
    let instance = unsafe { entry.create_instance(&instance_info, None) }
        .map_err(|error| format!("Vulkan instance creation failed: {error}"))?;
    let result = unsafe { instance.enumerate_physical_devices() }
        .map(|devices| {
            devices
                .into_iter()
                .enumerate()
                .filter_map(|(index, device)| {
                    let properties = unsafe { instance.get_physical_device_properties(device) };
                    (properties.device_type != vk::PhysicalDeviceType::CPU).then_some(index)
                })
                .collect()
        })
        .map_err(|error| format!("Vulkan device enumeration failed: {error}"));
    unsafe { instance.destroy_instance(None) };
    result
}

fn probe_vulkan_logical_device(
    instance: &ash::Instance,
    physical_device: ash::vk::PhysicalDevice,
) -> Probe<()> {
    use ash::vk;

    let queue_families =
        unsafe { instance.get_physical_device_queue_family_properties(physical_device) };
    let Some((queue_family_index, _)) = queue_families
        .iter()
        .enumerate()
        .filter(|(_, family)| family.queue_count > 0)
        .max_by_key(|(_, family)| {
            let supports_graphics = family.queue_flags.contains(vk::QueueFlags::GRAPHICS);
            let supports_compute = family.queue_flags.contains(vk::QueueFlags::COMPUTE);
            (
                supports_graphics as u8 + supports_compute as u8,
                supports_graphics as u8,
            )
        })
    else {
        return Probe::Unavailable("Vulkan device has no graphics or compute queue".into());
    };
    let Ok(queue_family_index) = u32::try_from(queue_family_index) else {
        return Probe::Failed("Vulkan queue family index exceeds u32".into());
    };
    let queue_priorities = [1.0_f32];
    let queue_info = vk::DeviceQueueCreateInfo::default()
        .queue_family_index(queue_family_index)
        .queue_priorities(&queue_priorities);
    let device_info =
        vk::DeviceCreateInfo::default().queue_create_infos(std::slice::from_ref(&queue_info));
    match unsafe { instance.create_device(physical_device, &device_info, None) } {
        Ok(device) => {
            unsafe { device.destroy_device(None) };
            Probe::Connected(())
        }
        Err(error) => Probe::Failed(format!("Vulkan logical-device creation failed: {error}")),
    }
}

fn gpu_probe_failure(loader: Probe<()>, physical_device: Probe<()>) -> GpuProbe {
    GpuProbe {
        vendor: "Unknown".into(),
        device: "No usable Vulkan physical device".into(),
        device_type: "unknown".into(),
        driver_version_raw: None,
        api_version: None,
        vulkan_loader: loader,
        physical_device,
        vulkan_device_extensions: Probe::NotAttempted,
        logical_device_created: false,
        logical_device_creation: Probe::NotAttempted,
        vaapi: Vec::new(),
        nvenc: Vec::new(),
        nvdec: Vec::new(),
        active_in_pipeline: false,
    }
}

fn probe_wayland() -> (Probe<()>, Vec<String>) {
    let configured =
        env::var_os("WAYLAND_DISPLAY").is_some() || env::var_os("WAYLAND_SOCKET").is_some();
    let connection = match Connection::connect_to_env() {
        Ok(connection) => connection,
        Err(error) => {
            return (
                connection_failure(configured, "Wayland", error.to_string()),
                Vec::new(),
            );
        }
    };

    match registry_queue_init::<WaylandRegistryState>(&connection) {
        Ok((globals, _queue)) => {
            let protocols = globals
                .contents()
                .clone_list()
                .into_iter()
                .map(|global| global.interface)
                .collect();
            (Probe::Connected(()), protocols)
        }
        Err(error) => (
            Probe::Failed(format!("Wayland registry roundtrip: {error}")),
            Vec::new(),
        ),
    }
}

fn connection_failure<T>(configured: bool, subsystem: &str, detail: String) -> Probe<T> {
    if configured {
        Probe::Failed(format!("{subsystem} connection failed: {detail}"))
    } else {
        Probe::Unavailable(format!("no {subsystem} endpoint configured"))
    }
}

fn probe_v4l2_cameras() -> (Probe<()>, Vec<CameraProbe>) {
    use std::fs;
    use std::io::ErrorKind;

    let entries = match fs::read_dir("/dev") {
        Ok(entries) => entries,
        Err(error) => {
            let reason = format!("cannot enumerate /dev for V4L2 devices: {error}");
            let outcome = match error.kind() {
                ErrorKind::PermissionDenied => Probe::Denied(reason),
                ErrorKind::NotFound => Probe::Unavailable(reason),
                _ => Probe::Failed(reason),
            };
            return (outcome, Vec::new());
        }
    };
    let mut paths: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("video"))
        })
        .collect();
    paths.sort();

    let mut cameras = Vec::new();
    for path in paths {
        let label_path = path.to_string_lossy().into_owned();
        let device = match V4lDevice::with_path(&path) {
            Ok(device) => device,
            Err(error) => {
                let detail = error.to_string();
                let state = match classify_linux_v4l2_failure(error.kind(), error.raw_os_error()) {
                    LinuxV4l2FailureClass::PermissionDenied => Probe::Denied(detail),
                    LinuxV4l2FailureClass::Busy => {
                        Probe::Unavailable(format!("V4L2 device is busy: {detail}"))
                    }
                    LinuxV4l2FailureClass::Disconnected => {
                        Probe::Unavailable(format!("V4L2 device disappeared: {detail}"))
                    }
                    LinuxV4l2FailureClass::Unsupported => {
                        Probe::Unavailable(format!("V4L2 device query is unsupported: {detail}"))
                    }
                    LinuxV4l2FailureClass::Other => Probe::Failed(detail),
                };
                cameras.push(CameraProbe {
                    path: label_path,
                    label: None,
                    device_open: state,
                    stream_started: false,
                    single_planar_capture: false,
                    multi_planar_capture: false,
                    streaming_io: false,
                    formats: Vec::new(),
                    formats_error: None,
                });
                continue;
            }
        };
        let capabilities = match device.query_caps() {
            Ok(capabilities) => capabilities,
            Err(error) => {
                cameras.push(CameraProbe {
                    path: label_path,
                    label: None,
                    device_open: Probe::Failed(format!("V4L2 capability query failed: {error}")),
                    stream_started: false,
                    single_planar_capture: false,
                    multi_planar_capture: false,
                    streaming_io: false,
                    formats: Vec::new(),
                    formats_error: None,
                });
                continue;
            }
        };
        let is_capture = capabilities
            .capabilities
            .intersects(V4lFlags::VIDEO_CAPTURE | V4lFlags::VIDEO_CAPTURE_MPLANE);
        if !is_capture {
            continue;
        }
        let (formats, formats_error) = match device.enum_formats() {
            Ok(formats) => (
                formats
                    .into_iter()
                    .map(|format| format!("{} ({})", format.description, format.fourcc))
                    .collect(),
                None,
            ),
            Err(error) => (
                Vec::new(),
                Some(format!("V4L2 format enumeration failed: {error}")),
            ),
        };
        cameras.push(CameraProbe {
            path: label_path,
            label: Some(capabilities.card),
            device_open: Probe::Connected(()),
            stream_started: false,
            single_planar_capture: capabilities.capabilities.contains(V4lFlags::VIDEO_CAPTURE),
            multi_planar_capture: capabilities
                .capabilities
                .contains(V4lFlags::VIDEO_CAPTURE_MPLANE),
            streaming_io: capabilities.capabilities.contains(V4lFlags::STREAMING),
            formats,
            formats_error,
        });
    }
    (Probe::Connected(()), cameras)
}

fn probe_session_bus(
    protocols: &[String],
) -> (Probe<()>, Probe<u32>, Probe<PortalBackend>, CompositorProbe) {
    let connection = match BusConnection::session() {
        Ok(connection) => connection,
        Err(error) => {
            let reason = format!("session D-Bus unavailable: {error}");
            return (
                Probe::Failed(reason.clone()),
                Probe::Failed(reason.clone()),
                Probe::Failed(reason.clone()),
                Probe::Failed(reason),
            );
        }
    };

    let dbus = match Proxy::new(
        &connection,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    ) {
        Ok(proxy) => proxy,
        Err(error) => {
            let reason = format!("cannot create session-bus probe: {error}");
            return (
                Probe::Failed(reason.clone()),
                Probe::Failed(reason.clone()),
                Probe::Failed(reason.clone()),
                Probe::Failed(reason),
            );
        }
    };

    let portal_owned = match name_has_owner(&dbus, "org.freedesktop.portal.Desktop") {
        Ok(owned) => owned,
        Err(error) => {
            let reason = format!("portal service owner query failed: {error}");
            return (
                Probe::Failed(reason.clone()),
                Probe::Failed(reason.clone()),
                Probe::Failed(reason.clone()),
                probe_compositor(&dbus, protocols),
            );
        }
    };
    let portal_service = if portal_owned {
        Probe::Connected(())
    } else {
        Probe::Unavailable("org.freedesktop.portal.Desktop has no owner".to_owned())
    };

    let portal_interface = if !portal_owned {
        Probe::Unavailable(
            "ScreenCast interface cannot be queried without the portal service".to_owned(),
        )
    } else {
        match Proxy::new(
            &connection,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.ScreenCast",
        ) {
            Ok(proxy) => match proxy.get_property::<u32>("version") {
                Ok(version) => Probe::Connected(version),
                Err(error) => {
                    Probe::Unavailable(format!("ScreenCast interface unavailable: {error}"))
                }
            },
            Err(error) => Probe::Failed(format!("cannot create ScreenCast probe: {error}")),
        }
    };

    let portal_backend = if portal_owned {
        probe_screencast_portal_backend(&dbus)
    } else {
        Probe::Unavailable("Portal backend cannot be selected without the Portal service".into())
    };

    let compositor = probe_compositor(&dbus, protocols);
    (portal_service, portal_interface, portal_backend, compositor)
}

const SCREENCAST_IMPL_INTERFACE: &str = "org.freedesktop.impl.portal.ScreenCast";

fn probe_screencast_portal_backend(dbus: &Proxy<'_>) -> Probe<PortalBackend> {
    let config = match read_effective_portal_config() {
        Ok(config) => config,
        Err(error) => return Probe::Failed(format!("cannot read Portal backend config: {error}")),
    };
    let Some(config) = config else {
        return Probe::NotAttempted;
    };
    let candidates = match read_portal_backend_candidates() {
        Ok(candidates) => candidates,
        Err(error) => {
            return Probe::Failed(format!("cannot read Portal backend metadata: {error}"));
        }
    };
    let selected = select_screencast_portal_backend(Some(&config), &candidates, &[]);
    let Probe::Advertised(backend) = selected else {
        return selected;
    };
    match name_has_owner(dbus, &backend.service_name) {
        Ok(true) => Probe::Connected(backend),
        Ok(false) => Probe::Advertised(backend),
        Err(error) => Probe::Failed(format!(
            "Portal backend owner query for {} failed: {error}",
            backend.service_name
        )),
    }
}

/// Follow the XDG portal configuration search order, keeping environment
/// values as selection hints rather than treating them as runtime evidence.
fn read_effective_portal_config() -> Result<Option<String>, String> {
    let home = env::var_os("HOME").map(PathBuf::from);
    let config_home = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|path| path.join(".config")));
    let data_home = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|path| path.join(".local/share")));
    let mut roots = Vec::new();
    if let Some(path) = config_home {
        roots.push(path);
    }
    roots.extend(env_path_list("XDG_CONFIG_DIRS", &["/etc/xdg"]));
    roots.push(PathBuf::from("/etc"));
    if let Some(path) = data_home {
        roots.push(path);
    }
    roots.extend(env_path_list(
        "XDG_DATA_DIRS",
        &["/usr/local/share", "/usr/share"],
    ));
    roots.push(PathBuf::from("/usr/share"));
    deduplicate_paths(&mut roots);

    let desktops = env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .map(str::trim)
        .filter(|desktop| !desktop.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();
    for root in roots {
        let directory = root.join("xdg-desktop-portal");
        for desktop in &desktops {
            let path = directory.join(format!("{desktop}-portals.conf"));
            if path.is_file() {
                return fs::read_to_string(&path)
                    .map(Some)
                    .map_err(|error| format!("{}: {error}", path.display()));
            }
        }
        let path = directory.join("portals.conf");
        if path.is_file() {
            return fs::read_to_string(&path)
                .map(Some)
                .map_err(|error| format!("{}: {error}", path.display()));
        }
    }
    Ok(None)
}

fn read_portal_backend_candidates() -> Result<Vec<PortalBackendCandidate>, String> {
    let home = env::var_os("HOME").map(PathBuf::from);
    let data_home = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|path| path.join(".local/share")));
    let mut roots = Vec::new();
    if let Some(path) = data_home {
        roots.push(path);
    }
    roots.extend(env_path_list(
        "XDG_DATA_DIRS",
        &["/usr/local/share", "/usr/share"],
    ));
    roots.push(PathBuf::from("/usr/share"));
    deduplicate_paths(&mut roots);

    let mut candidates = std::collections::BTreeMap::new();
    for root in roots {
        let directory = root.join("xdg-desktop-portal/portals");
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("{}: {error}", directory.display())),
        };
        let mut paths = entries
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("{}: {error}", directory.display()))?;
        paths.sort();
        for path in paths.into_iter().filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "portal")
        }) {
            let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if candidates.contains_key(id) {
                continue;
            }
            let contents = fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if let Some((service_name, interfaces)) = portal_metadata(&contents) {
                candidates.insert(
                    id.to_owned(),
                    PortalBackendCandidate {
                        backend: PortalBackend {
                            id: id.to_owned(),
                            service_name,
                        },
                        supports_screencast: interfaces
                            .split(';')
                            .any(|interface| interface.trim() == SCREENCAST_IMPL_INTERFACE),
                    },
                );
            }
        }
    }
    Ok(candidates.into_values().collect())
}

fn env_path_list(variable: &str, defaults: &[&str]) -> Vec<PathBuf> {
    match env::var_os(variable) {
        Some(value) if !value.is_empty() => env::split_paths(&value).collect(),
        _ => defaults.iter().map(PathBuf::from).collect(),
    }
}

fn deduplicate_paths(paths: &mut Vec<PathBuf>) {
    let mut unique = Vec::with_capacity(paths.len());
    for path in paths.drain(..) {
        if !unique.contains(&path) {
            unique.push(path);
        }
    }
    *paths = unique;
}

fn portal_metadata(contents: &str) -> Option<(String, String)> {
    let mut in_portal_section = false;
    let mut service_name = None;
    let mut interfaces = None;
    for line in contents.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_portal_section = line[1..line.len() - 1].trim() == "portal";
            continue;
        }
        if !in_portal_section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "DBusName" => service_name = Some(value.trim().to_owned()),
            "Interfaces" => interfaces = Some(value.trim().to_owned()),
            _ => {}
        }
    }
    Some((service_name?, interfaces?))
}

fn name_has_owner(proxy: &Proxy<'_>, name: &str) -> zbus::Result<bool> {
    proxy.call("NameHasOwner", &(name,))
}

fn probe_compositor(dbus: &Proxy<'_>, protocols: &[String]) -> CompositorProbe {
    let mutter_owner = match name_has_owner(dbus, "org.gnome.Mutter.DisplayConfig") {
        Ok(owner) => owner,
        Err(error) => return Probe::Failed(format!("Mutter owner query failed: {error}")),
    };
    let gnome_shell_owner = match name_has_owner(dbus, "org.gnome.Shell") {
        Ok(owner) => owner,
        Err(error) => return Probe::Failed(format!("GNOME Shell owner query failed: {error}")),
    };
    let kwin_owner = match name_has_owner(dbus, "org.kde.KWin") {
        Ok(owner) => owner,
        Err(error) => return Probe::Failed(format!("KWin owner query failed: {error}")),
    };
    classify_linux_compositor(mutter_owner, gnome_shell_owner, kwin_owner, protocols)
}

#[derive(Clone)]
struct PipeWireNodeDiscovery {
    node: PipeWireNode,
    display_name: String,
}

fn probe_pipewire() -> (
    Probe<()>,
    Probe<PipeWireServerIdentity>,
    Vec<PipeWireNodeDiscovery>,
    Probe<()>,
) {
    PIPEWIRE_INIT.call_once(pw::init);

    let mainloop = match pw::main_loop::MainLoopBox::new(None) {
        Ok(mainloop) => mainloop,
        Err(error) => {
            let reason = format!("PipeWire main loop creation failed: {error}");
            return (
                Probe::Failed(reason.clone()),
                Probe::Failed(reason),
                Vec::new(),
                Probe::NotAttempted,
            );
        }
    };
    let context = match pw::context::ContextBox::new(mainloop.loop_(), None) {
        Ok(context) => context,
        Err(error) => {
            let reason = format!("PipeWire context creation failed: {error}");
            return (
                Probe::Failed(reason.clone()),
                Probe::Failed(reason),
                Vec::new(),
                Probe::NotAttempted,
            );
        }
    };
    let core = match context.connect(None) {
        Ok(core) => core,
        Err(error) => {
            let reason = format!("PipeWire server connection failed: {error}");
            return (
                Probe::Unavailable(reason.clone()),
                Probe::Unavailable(reason),
                Vec::new(),
                Probe::NotAttempted,
            );
        }
    };
    let registry = match core.get_registry() {
        Ok(registry) => registry,
        Err(error) => {
            let reason = format!("PipeWire registry request failed: {error}");
            return (
                Probe::Failed(reason.clone()),
                Probe::Failed(reason),
                Vec::new(),
                Probe::NotAttempted,
            );
        }
    };

    let nodes = Rc::new(RefCell::new(Vec::new()));
    let nodes_for_listener = Rc::clone(&nodes);
    let _registry_listener = registry
        .add_listener_local()
        .global(move |global| {
            if global.type_.to_str() != "PipeWire:Interface:Node" {
                return;
            }
            let props = global.props.as_ref();
            let media_class = props
                .and_then(|props| props.get("media.class"))
                .unwrap_or("unknown")
                .to_owned();
            let name = props
                .and_then(|props| props.get("node.name"))
                .filter(|value| !value.trim().is_empty())
                .or_else(|| props.and_then(|props| props.get("node.description")))
                .unwrap_or("unnamed-node")
                .to_owned();
            let display_name = props
                .and_then(|props| props.get("node.description"))
                .filter(|value| !value.trim().is_empty())
                .or_else(|| {
                    props
                        .and_then(|props| props.get("node.nick"))
                        .filter(|value| !value.trim().is_empty())
                })
                .or_else(|| {
                    props
                        .and_then(|props| props.get("device.description"))
                        .filter(|value| !value.trim().is_empty())
                })
                .or_else(|| {
                    props
                        .and_then(|props| props.get("device.nick"))
                        .filter(|value| !value.trim().is_empty())
                })
                .unwrap_or(&name)
                .trim()
                .to_owned();
            nodes_for_listener.borrow_mut().push(PipeWireNodeDiscovery {
                node: PipeWireNode {
                    id: global.id,
                    media_class,
                    name,
                    active: false,
                },
                display_name,
            });
        })
        .register();

    let done = Rc::new(Cell::new(false));
    let done_for_listener = Rc::clone(&done);
    let server_identity = Rc::new(RefCell::new(None));
    let identity_for_listener = Rc::clone(&server_identity);
    let pending = match core.sync(0) {
        Ok(pending) => pending,
        Err(error) => {
            let reason = format!("PipeWire registry sync failed: {error}");
            return (
                Probe::Failed(reason.clone()),
                Probe::Failed(reason),
                Vec::new(),
                Probe::NotAttempted,
            );
        }
    };
    let _core_listener = core
        .add_listener_local()
        .info(move |info| {
            *identity_for_listener.borrow_mut() = Some(PipeWireServerIdentity {
                name: info.name().to_owned(),
                version: info.version().to_owned(),
            });
        })
        .done(move |id, seq| {
            if id == pw::core::PW_ID_CORE && seq == pending {
                done_for_listener.set(true);
            }
        })
        .register();

    let deadline = Instant::now() + Duration::from_millis(500);
    while !done.get() && Instant::now() < deadline {
        let result = mainloop
            .loop_()
            .iterate(pw::loop_::Timeout::Finite(Duration::from_millis(25)));
        if result < 0 {
            let reason = "PipeWire main loop iteration failed".to_owned();
            return (
                Probe::Failed(reason.clone()),
                Probe::Failed(reason),
                nodes.borrow().clone(),
                Probe::NotAttempted,
            );
        }
    }

    if !done.get() {
        let reason = "PipeWire registry did not answer within 500 ms".to_owned();
        return (
            Probe::Failed(reason.clone()),
            Probe::Failed(reason),
            nodes.borrow().clone(),
            Probe::NotAttempted,
        );
    }

    let server_identity = match server_identity.borrow().clone() {
        Some(identity) if !identity.name.is_empty() && !identity.version.is_empty() => {
            Probe::Connected(identity)
        }
        _ => Probe::Failed("PipeWire core did not provide server identity".to_owned()),
    };
    (
        Probe::Connected(()),
        server_identity,
        nodes.borrow().clone(),
        Probe::NotAttempted,
    )
}

/// Lists PipeWire audio-source nodes from the registry without opening media
/// streams or requesting microphone access.
pub fn discover_linux_pipewire_audio_sources() -> Result<Vec<PipeWireNode>, String> {
    let (server, _, nodes, _) = probe_pipewire();
    match server {
        Probe::Connected(()) => Ok(nodes
            .into_iter()
            .filter(|discovered| discovered.node.media_class == "Audio/Source")
            .map(|discovered| discovered.node)
            .collect()),
        Probe::Unavailable(reason) | Probe::Failed(reason) | Probe::Denied(reason) => Err(reason),
        Probe::Cancelled => Err("PipeWire registry probe was cancelled".to_owned()),
        Probe::NotAttempted => Err("PipeWire registry probe was not attempted".to_owned()),
        Probe::Advertised(()) => Err("PipeWire was advertised but not connected".to_owned()),
    }
}

/// Lists PipeWire audio source and sink endpoints without opening streams.
/// Endpoint identifiers use `node.name`, which remains stable across PipeWire
/// global-id changes and can be passed back as a stream target. Defaults are
/// resolved through WirePlumber's current default-node aliases when available.
pub fn discover_linux_pipewire_audio_endpoints() -> Result<Vec<AudioEndpoint>, String> {
    let (server, _, nodes, _) = probe_pipewire();
    match server {
        Probe::Connected(()) => {
            let default_source = default_pipewire_audio_node_name("source");
            let default_sink = default_pipewire_audio_node_name("sink");
            let bluetooth_cards = discover_linux_pipewire_bluetooth_cards().unwrap_or_default();
            let mut endpoints = Vec::new();
            for discovered in nodes {
                let PipeWireNodeDiscovery { node, display_name } = discovered;
                let direction = match node.media_class.as_str() {
                    "Audio/Source" => AudioDirection::Input,
                    "Audio/Sink" => AudioDirection::Output,
                    _ => continue,
                };
                if direction == AudioDirection::Input
                    && node.name.starts_with("bluez_input.")
                    && let Some(card) = bluetooth_cards
                        .iter()
                        .find(|card| bluetooth_endpoint_matches(&node.name, &card.device_name))
                {
                    // Use one stable logical input id across A2DP/HFP profile
                    // transitions, even when the concrete source node name
                    // changes or disappears.
                    let id = bluetooth_microphone_endpoint_id(&card.device_name);
                    endpoints.push(AudioEndpoint {
                        id: id.clone(),
                        name: card.description.clone(),
                        direction,
                        is_default: default_source.as_deref().is_some_and(|name| {
                            bluetooth_endpoint_matches(name, &card.device_name)
                        }),
                    });
                    continue;
                }
                let is_default = match direction {
                    AudioDirection::Input => default_source.as_deref() == Some(node.name.as_str()),
                    AudioDirection::Output => default_sink.as_deref() == Some(node.name.as_str()),
                };
                endpoints.push(AudioEndpoint {
                    id: node.name.clone(),
                    name: if display_name.trim().is_empty() {
                        node.name
                    } else {
                        display_name
                    },
                    direction,
                    is_default,
                });
            }
            for card in bluetooth_cards
                .iter()
                .filter(|card| card.voice_profile_available())
            {
                let id = bluetooth_microphone_endpoint_id(&card.device_name);
                if endpoints.iter().any(|endpoint| endpoint.id == id) {
                    continue;
                }
                endpoints.push(AudioEndpoint {
                    id,
                    name: card.description.clone(),
                    direction: AudioDirection::Input,
                    is_default: default_source
                        .as_deref()
                        .is_some_and(|name| bluetooth_endpoint_matches(name, &card.device_name)),
                });
            }
            Ok(endpoints)
        }
        Probe::Unavailable(reason) | Probe::Failed(reason) | Probe::Denied(reason) => Err(reason),
        Probe::Cancelled => Err("PipeWire registry probe was cancelled".to_owned()),
        Probe::NotAttempted => Err("PipeWire registry probe was not attempted".to_owned()),
        Probe::Advertised(()) => Err("PipeWire was advertised but not connected".to_owned()),
    }
}

/// Bluetooth device profile inventory used to present a headset microphone
/// even while A2DP has removed its actual PipeWire source node. This is a
/// read-only `pw-dump`; it never changes the selected profile or opens a stream.
pub(crate) fn discover_linux_pipewire_bluetooth_cards()
-> Result<Vec<LinuxPipeWireBluetoothCard>, String> {
    let output = run_bounded_command("pw-dump", &[])?;
    if !output.status.success() {
        return Err(format!(
            "pw-dump failed while listing Bluetooth audio profiles: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let dump: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("PipeWire returned malformed device information: {error}"))?;
    Ok(parse_linux_pipewire_bluetooth_cards(&dump))
}

#[derive(Clone, Debug)]
pub(crate) struct LinuxPipeWireBluetoothCard {
    pub id: u32,
    pub device_name: String,
    pub description: String,
    pub active_profile: String,
    pub active_profile_index: Option<u32>,
    pub profiles: Vec<LinuxPipeWireBluetoothProfile>,
}

impl LinuxPipeWireBluetoothCard {
    pub fn voice_profile_available(&self) -> bool {
        self.profiles.iter().any(|profile| {
            profile.available
                && matches!(
                    profile.name.as_str(),
                    "headset-head-unit" | "headset-head-unit-cvsd" | "headset-head-unit-msbc"
                )
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) struct LinuxPipeWireBluetoothProfile {
    pub name: String,
    pub index: u32,
    pub available: bool,
}

pub(crate) fn parse_linux_pipewire_bluetooth_cards(
    dump: &serde_json::Value,
) -> Vec<LinuxPipeWireBluetoothCard> {
    dump.as_array()
        .into_iter()
        .flatten()
        .filter_map(|object| {
            if object.get("type")?.as_str()? != "PipeWire:Interface:Device" {
                return None;
            }
            let props = object.pointer("/info/props")?;
            if props.get("device.api")?.as_str()? != "bluez5"
                || props
                    .get("api.bluez5.connection")
                    .and_then(serde_json::Value::as_str)
                    == Some("disconnected")
            {
                return None;
            }
            let id = object
                .get("id")?
                .as_u64()
                .and_then(|id| u32::try_from(id).ok())?;
            let device_name = props.get("device.name")?.as_str()?.to_owned();
            let description = props
                .get("device.description")
                .or_else(|| props.get("device.nick"))
                .and_then(serde_json::Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| device_name.clone());
            let active = object.pointer("/info/params/Profile/0");
            let active_profile = active
                .and_then(|profile| profile.get("name"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let active_profile_index = active
                .and_then(|profile| profile.get("index"))
                .and_then(serde_json::Value::as_u64)
                .and_then(|index| u32::try_from(index).ok());
            let profiles = object
                .pointer("/info/params/EnumProfile")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|profile| {
                    Some(LinuxPipeWireBluetoothProfile {
                        name: profile.get("name")?.as_str()?.to_owned(),
                        index: profile
                            .get("index")?
                            .as_u64()
                            .and_then(|index| u32::try_from(index).ok())?,
                        available: profile.get("available").and_then(serde_json::Value::as_str)
                            != Some("no"),
                    })
                })
                .collect();
            Some(LinuxPipeWireBluetoothCard {
                id,
                device_name,
                description,
                active_profile,
                active_profile_index,
                profiles,
            })
        })
        .collect()
}

fn bluetooth_microphone_endpoint_id(device_name: &str) -> String {
    let suffix = device_name
        .strip_prefix("bluez_card.")
        .unwrap_or(device_name);
    format!("bluez_input.{suffix}")
}

fn bluetooth_endpoint_matches(endpoint_name: &str, device_name: &str) -> bool {
    let endpoint_suffix = endpoint_name
        .strip_prefix("bluez_input.")
        .or_else(|| endpoint_name.strip_prefix("bluez_output."));
    let device_suffix = device_name.strip_prefix("bluez_card.");
    let (Some(endpoint_suffix), Some(device_suffix)) = (endpoint_suffix, device_suffix) else {
        return false;
    };
    endpoint_suffix == device_suffix
        || endpoint_suffix
            .strip_prefix(device_suffix)
            .is_some_and(|tail| tail.starts_with('.'))
}

fn default_pipewire_audio_node_name(direction: &str) -> Option<String> {
    let (alias, listing, media_type) = match direction {
        "source" => ("@DEFAULT_AUDIO_SOURCE@", "sources", "audio/source"),
        "sink" => ("@DEFAULT_AUDIO_SINK@", "sinks", "audio/sink"),
        _ => return None,
    };
    if let Ok(output) = run_bounded_command("wpctl", &["inspect", alias])
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(name) = text.lines().find_map(|line| {
            let (_, value) = line.split_once("node.name")?;
            let (_, value) = value.split_once('=')?;
            let value = value.trim().trim_matches('"').trim_matches('\'');
            (!value.is_empty()).then(|| value.to_owned())
        }) {
            return Some(name);
        }
    }
    let output = run_bounded_command("wpctl", &["list", "audio", listing]).ok()?;
    if !output.status.success() {
        return None;
    }
    let listing_text = String::from_utf8_lossy(&output.stdout);
    listing_text.lines().find_map(|line| {
        let mut columns = line.split_whitespace();
        columns.next()?.parse::<u32>().ok()?;
        let name = columns.next()?;
        if columns.next()? != media_type || !columns.any(|column| column == "*") {
            return None;
        }
        Some(name.to_owned())
    })
}

fn add_unprobed_capabilities(report: &mut CapabilityReport) {
    for (resource, backend, reason) in [
        (
            ResourceKind::Gpu,
            "vulkan-egl",
            "EGL interop probes are not implemented",
        ),
        (
            ResourceKind::Compositor,
            "linux-native-renderer",
            "native compositor probe is not implemented",
        ),
    ] {
        if resource == ResourceKind::Compositor {
            continue;
        }
        report.push(CapabilityRecord::new(
            resource,
            backend,
            EvidenceLevel::Unknown,
            Some(reason),
        ));
    }
    add_linux_hardware_codec_capabilities(report);
}

pub(super) const CODEC_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

fn add_linux_hardware_codec_capabilities(report: &mut CapabilityReport) {
    let render_nodes = drm_render_nodes();
    let decoder_probe = ffmpeg_h264::probe_h264_hardware_decoder(64, 48);
    match &decoder_probe {
        Ok(device) => {
            let backend = match device {
                ffmpeg_h264::H264HardwareDecoderDevice::Nvdec { .. } => "nvdec:h264",
                ffmpeg_h264::H264HardwareDecoderDevice::Qsv { .. } => "qsv:h264",
                ffmpeg_h264::H264HardwareDecoderDevice::VulkanVideo { .. } => "vulkan-video:h264",
                ffmpeg_h264::H264HardwareDecoderDevice::Vaapi { .. } => "vaapi:h264",
            };
            report.push(
                CapabilityRecord::new(
                    ResourceKind::VideoDecoder,
                    "ffmpeg-h264-hardware-decoder",
                    EvidenceLevel::Probed,
                    Some("FFmpeg decoded one OpenH264-generated H.264 frame through the selected hardware device"),
                )
                .with_fact("selected_backend", backend)
                .with_fact("session_created", "true")
                .with_fact("engine_adapter_integrated", "true")
                .with_fact("active_in_pipeline", "false"),
            );
        }
        Err(reason) => report.push(
            CapabilityRecord::new(
                ResourceKind::VideoDecoder,
                "ffmpeg-h264-hardware-decoder",
                EvidenceLevel::Failed,
                Some(reason.clone()),
            )
            .with_fact("session_created", "false")
            .with_fact("engine_adapter_integrated", "true")
            .with_fact("software_fallback_backend", "OpenH264Software")
            .with_fact("software_fallback_implemented", "true")
            .with_fact("active_in_pipeline", "false"),
        ),
    }
    let encoder_probe = superiorteams_media_core::codec::VideoEncoderConfig::new(
        superiorteams_media_core::codec::VideoCodec::H264,
        superiorteams_media_core::codec::VideoCodecProfile::H264Baseline,
        640,
        480,
        30,
        1,
        250_000,
        30,
        superiorteams_media_core::codec::HardwareAccelerationPolicy::PreferHardware,
    )
    .map_err(|error| error.to_string())
    .and_then(ffmpeg_h264::probe_h264_hardware_encoder);
    match &encoder_probe {
        Ok(device) => {
            let backend = match device {
                ffmpeg_h264::H264HardwareEncoderDevice::Nvenc { cuda_ordinal } => {
                    format!("nvenc:cuda:{cuda_ordinal}")
                }
                ffmpeg_h264::H264HardwareEncoderDevice::Qsv { render_node } => {
                    format!("qsv:{}", render_node.display())
                }
                ffmpeg_h264::H264HardwareEncoderDevice::VulkanVideo {
                    physical_device_index,
                } => format!("vulkan-video:device:{physical_device_index}"),
                ffmpeg_h264::H264HardwareEncoderDevice::Vaapi { render_node, .. } => {
                    format!("vaapi:{}", render_node.display())
                }
            };
            report.push(
                CapabilityRecord::new(
                    ResourceKind::VideoEncoder,
                    "ffmpeg-h264-hardware-encoder",
                    EvidenceLevel::Probed,
                    Some("FFmpeg encoded synthetic H.264 frames through the selected hardware device"),
                )
                .with_fact("selected_backend", backend)
                .with_fact("session_created", "true")
                .with_fact("engine_adapter_integrated", "true")
                .with_fact("active_in_pipeline", "false"),
            );
        }
        Err(reason) => report.push(
            CapabilityRecord::new(
                ResourceKind::VideoEncoder,
                "ffmpeg-h264-hardware-encoder",
                EvidenceLevel::Failed,
                Some(format!(
                    "FFmpeg hardware H.264 encoder probe failed: {reason}"
                )),
            )
            .with_fact("session_created", "false")
            .with_fact("engine_adapter_integrated", "true")
            .with_fact("software_fallback_backend", "OpenH264Software")
            .with_fact("software_fallback_implemented", "true")
            .with_fact("active_in_pipeline", "false"),
        ),
    }

    let hevc_main_software_probe = video_codec::probe_hevc_main_software_roundtrip();
    for (resource, backend) in [
        (ResourceKind::VideoEncoder, "ffmpeg:libx265:software"),
        (ResourceKind::VideoDecoder, "ffmpeg:hevc:software"),
    ] {
        match &hevc_main_software_probe {
            Ok(()) => report.push(
                CapabilityRecord::new(
                    resource,
                    backend,
                    EvidenceLevel::Probed,
                    Some("FFmpeg encoded and software-decoded a bounded synthetic HEVC Main 8-bit frame"),
                )
                .with_fact("codec", "hevc")
                .with_fact("profile", "main-8bit-420")
                .with_fact("session_created", "true")
                .with_fact("engine_adapter_integrated", "true")
                .with_fact("hardware_selected", "false")
                .with_fact("active_in_pipeline", "false"),
            ),
            Err(reason) => report.push(
                CapabilityRecord::new(
                    resource,
                    backend,
                    EvidenceLevel::Failed,
                    Some(format!("Linux HEVC Main 8-bit software probe failed: {reason}")),
                )
                .with_fact("codec", "hevc")
                .with_fact("profile", "main-8bit-420")
                .with_fact("session_created", "false")
                .with_fact("engine_adapter_integrated", "true")
                .with_fact("hardware_selected", "false")
                .with_fact("active_in_pipeline", "false"),
            ),
        }
    }
    let hevc_main10_software_probe = video_codec::probe_hevc_main10_software_roundtrip();
    for (resource, backend) in [
        (ResourceKind::VideoEncoder, "ffmpeg:libx265-main10:software"),
        (ResourceKind::VideoDecoder, "ffmpeg:hevc-main10:software"),
    ] {
        match &hevc_main10_software_probe {
            Ok(()) => report.push(
                CapabilityRecord::new(
                    resource,
                    backend,
                    EvidenceLevel::Probed,
                    Some("FFmpeg encoded and decoded bounded HEVC Main10 frames with P010 input/output"),
                )
                .with_fact("codec", "hevc")
                .with_fact("profile", "main10-420")
                .with_fact("p010_path", "true")
                .with_fact("session_created", "true")
                .with_fact("engine_adapter_integrated", "true")
                .with_fact("hardware_selected", "false")
                .with_fact("active_in_pipeline", "false"),
            ),
            Err(reason) => report.push(
                CapabilityRecord::new(
                    resource,
                    backend,
                    EvidenceLevel::Failed,
                    Some(format!("Linux HEVC Main10 software probe failed: {reason}")),
                )
                .with_fact("codec", "hevc")
                .with_fact("profile", "main10-420")
                .with_fact("p010_path", "false")
                .with_fact("session_created", "false")
                .with_fact("engine_adapter_integrated", "true")
                .with_fact("hardware_selected", "false")
                .with_fact("active_in_pipeline", "false"),
            ),
        }
    }

    let hevc_hardware_encoder_probe = video_codec::probe_hevc_main_hardware_encoder();
    match &hevc_hardware_encoder_probe {
        Ok(device) => report.push(
            CapabilityRecord::new(
                ResourceKind::VideoEncoder,
                "ffmpeg:hevc:hardware-encoder",
                EvidenceLevel::Probed,
                Some("FFmpeg encoded two bounded synthetic HEVC Main 8-bit frames through the selected hardware device"),
            )
            .with_fact("codec", "hevc")
            .with_fact("profile", "main-8bit-420")
            .with_fact("selected_backend", device)
            .with_fact("session_created", "true")
            .with_fact("engine_adapter_integrated", "true")
            .with_fact("software_fallback_backend", "ffmpeg:libx265")
            .with_fact("active_in_pipeline", "false"),
        ),
        Err(reason) => report.push(
            CapabilityRecord::new(
                ResourceKind::VideoEncoder,
                "ffmpeg:hevc:hardware-encoder",
                EvidenceLevel::Failed,
                Some(reason.clone()),
            )
            .with_fact("codec", "hevc")
            .with_fact("profile", "main-8bit-420")
            .with_fact("session_created", "false")
            .with_fact("engine_adapter_integrated", "true")
            .with_fact("software_fallback_backend", "ffmpeg:libx265")
            .with_fact("software_fallback_implemented", "true")
            .with_fact("active_in_pipeline", "false"),
        ),
    }

    let hevc_hardware_decoder_probe = video_codec::probe_hevc_main_hardware_decoder();
    match &hevc_hardware_decoder_probe {
        Ok(device) => report.push(
            CapabilityRecord::new(
                ResourceKind::VideoDecoder,
                "ffmpeg:hevc:hardware-decoder",
                EvidenceLevel::Probed,
                Some("FFmpeg decoded one bounded synthetic HEVC Main 8-bit frame through the selected hardware device and read it back as NV12"),
            )
            .with_fact("codec", "hevc")
            .with_fact("profile", "main-8bit-420")
            .with_fact("selected_backend", device)
            .with_fact("session_created", "true")
            .with_fact("engine_adapter_integrated", "true")
            .with_fact("software_fallback_backend", "ffmpeg:hevc")
            .with_fact("active_in_pipeline", "false"),
        ),
        Err(reason) => report.push(
            CapabilityRecord::new(
                ResourceKind::VideoDecoder,
                "ffmpeg:hevc:hardware-decoder",
                EvidenceLevel::Failed,
                Some(reason.clone()),
            )
            .with_fact("codec", "hevc")
            .with_fact("profile", "main-8bit-420")
            .with_fact("session_created", "false")
            .with_fact("engine_adapter_integrated", "true")
            .with_fact("software_fallback_backend", "ffmpeg:hevc")
            .with_fact("software_fallback_implemented", "true")
            .with_fact("active_in_pipeline", "false"),
        ),
    }

    for render_node in &render_nodes {
        let node_name = render_node
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("unknown-render-node");
        let args = [
            "--display",
            "drm",
            "--device",
            render_node.to_str().unwrap_or_default(),
        ];
        match run_bounded_command("vainfo", &args) {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout);
                let (encode, decode) = parse_vaapi_h264_profiles(&text);
                push_vaapi_h264_record(
                    report,
                    ResourceKind::VideoEncoder,
                    node_name,
                    &encode,
                    "VAEntrypointEncSlice",
                );
                push_vaapi_h264_record(
                    report,
                    ResourceKind::VideoDecoder,
                    node_name,
                    &decode,
                    "VAEntrypointVLD",
                );
            }
            Ok(output) => {
                let detail = command_output_text(&output);
                for resource in [ResourceKind::VideoEncoder, ResourceKind::VideoDecoder] {
                    report.push(
                        CapabilityRecord::new(
                            resource,
                            format!("vaapi:h264:{node_name}"),
                            EvidenceLevel::Failed,
                            Some(format!(
                                "vainfo could not initialize this DRM node: {detail}"
                            )),
                        )
                        .with_fact("device_path", render_node.display().to_string()),
                    );
                }
            }
            Err(reason) => {
                for resource in [ResourceKind::VideoEncoder, ResourceKind::VideoDecoder] {
                    report.push(
                        CapabilityRecord::new(
                            resource,
                            format!("vaapi:h264:{node_name}"),
                            EvidenceLevel::Unknown,
                            Some(reason.clone()),
                        )
                        .with_fact("device_path", render_node.display().to_string()),
                    );
                }
            }
        }
    }

    let nvidia_gpu_count = fs::read_dir("/proc/driver/nvidia/gpus")
        .ok()
        .map(|entries| entries.filter_map(Result::ok).count())
        .unwrap_or(0);
    for ordinal in 0..nvidia_gpu_count {
        let cuda_label = format!("cuda{ordinal}");
        let cuda_name = format!("nvenc_probe_{ordinal}");
        let device_spec = format!("cuda={cuda_name}:{ordinal}");
        let args = [
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-init_hw_device",
            &device_spec,
            "-filter_hw_device",
            &cuda_name,
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=1",
            "-frames:v",
            "1",
            "-vf",
            "format=nv12,hwupload",
            "-c:v",
            "h264_nvenc",
            "-f",
            "null",
            "-",
        ];
        match run_bounded_command("ffmpeg", &args) {
            Ok(output) if output.status.success() => report.push(
                CapabilityRecord::new(
                    ResourceKind::VideoEncoder,
                    format!("nvenc:h264:{cuda_label}"),
                    EvidenceLevel::Probed,
                    Some("FFmpeg encoded one synthetic H.264 frame through this CUDA ordinal"),
                )
                .with_fact("cuda_device", cuda_label)
                .with_fact("session_created", "true")
                .with_fact("engine_adapter_integrated", "true")
                .with_fact("active_in_pipeline", "false"),
            ),
            Ok(output) => report.push(
                CapabilityRecord::new(
                    ResourceKind::VideoEncoder,
                    format!("nvenc:h264:{cuda_label}"),
                    EvidenceLevel::Failed,
                    Some(format!(
                        "NVENC synthetic-frame probe failed: {}",
                        command_output_text(&output)
                    )),
                )
                .with_fact("cuda_device", cuda_label)
                .with_fact("session_created", "false")
                .with_fact("engine_adapter_integrated", "true")
                .with_fact("active_in_pipeline", "false"),
            ),
            Err(reason) => report.push(
                CapabilityRecord::new(
                    ResourceKind::VideoEncoder,
                    format!("nvenc:h264:{cuda_label}"),
                    EvidenceLevel::Unknown,
                    Some(reason),
                )
                .with_fact("cuda_device", cuda_label)
                .with_fact("session_created", "false")
                .with_fact("engine_adapter_integrated", "true")
                .with_fact("active_in_pipeline", "false"),
            ),
        }
    }

    if nvidia_gpu_count > 0 {
        let nvdec_library = [
            "/usr/lib64/libnvcuvid.so.1",
            "/lib64/libnvcuvid.so.1",
            "/usr/lib/x86_64-linux-gnu/libnvcuvid.so.1",
            "/lib/x86_64-linux-gnu/libnvcuvid.so.1",
            "/usr/lib/aarch64-linux-gnu/libnvcuvid.so.1",
        ]
        .into_iter()
        .find(|path| PathBuf::from(path).exists());
        let nvdec_selected = matches!(
            &decoder_probe,
            Ok(ffmpeg_h264::H264HardwareDecoderDevice::Nvdec { .. })
        );
        let nvdec_reason = match &decoder_probe {
            Ok(ffmpeg_h264::H264HardwareDecoderDevice::Nvdec { .. }) => {
                "FFmpeg decoded one synthetic H.264 frame with NVDEC".to_owned()
            }
            Ok(ffmpeg_h264::H264HardwareDecoderDevice::Qsv { .. }) => {
                "FFmpeg selected Intel Quick Sync; NVDEC was not selected".to_owned()
            }
            Ok(ffmpeg_h264::H264HardwareDecoderDevice::Vaapi { .. }) => {
                "FFmpeg selected VA-API; NVDEC was not selected".to_owned()
            }
            Ok(ffmpeg_h264::H264HardwareDecoderDevice::VulkanVideo { .. }) => {
                "FFmpeg selected Vulkan Video; NVDEC was not selected".to_owned()
            }
            Err(reason) => format!("NVDEC H.264 session probe failed: {reason}"),
        };
        report.push(
            CapabilityRecord::new(
                ResourceKind::VideoDecoder,
                "nvdec:h264",
                if nvdec_selected {
                    EvidenceLevel::Probed
                } else {
                    EvidenceLevel::Failed
                },
                Some(nvdec_reason),
            )
            .with_fact("nvidia_device_count", nvidia_gpu_count.to_string())
            .with_fact(
                "driver_library_path",
                nvdec_library.unwrap_or("not_found").to_owned(),
            )
            .with_fact("session_created", nvdec_selected.to_string())
            .with_fact("engine_adapter_integrated", "true")
            .with_fact("active_in_pipeline", "false"),
        );
    }

    if render_nodes.is_empty() {
        for resource in [ResourceKind::VideoEncoder, ResourceKind::VideoDecoder] {
            report.push(CapabilityRecord::new(
                resource,
                "vaapi:h264",
                EvidenceLevel::Unknown,
                Some("no DRM render nodes were found for a VA-API H.264 probe"),
            ));
        }
    }
    if !report
        .capabilities
        .iter()
        .any(|record| record.resource == ResourceKind::VideoDecoder)
    {
        report.push(CapabilityRecord::new(
            ResourceKind::VideoDecoder,
            "linux-hardware-codec-probe",
            EvidenceLevel::Unknown,
            Some("no VA-API H.264 decoder profile was found; NVDEC session probing is unavailable"),
        ));
    }
}

pub(super) fn drm_render_nodes() -> Vec<PathBuf> {
    let mut nodes = fs::read_dir("/dev/dri")
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("renderD"))
        })
        .collect::<Vec<_>>();
    nodes.sort();
    nodes
}

fn push_vaapi_h264_record(
    report: &mut CapabilityReport,
    resource: ResourceKind,
    node_name: &str,
    profiles: &[String],
    entrypoint: &str,
) {
    let evidence = if profiles.is_empty() {
        EvidenceLevel::Failed
    } else {
        EvidenceLevel::Advertised
    };
    let reason = profiles
        .is_empty()
        .then(|| format!("VA-API did not advertise an H.264 {entrypoint} profile on {node_name}"));
    let mut record = CapabilityRecord::new(
        resource,
        format!("vaapi:h264:{node_name}"),
        evidence,
        reason,
    )
    .with_fact("device_path", format!("/dev/dri/{node_name}"))
    .with_fact("entrypoint", entrypoint)
    .with_fact("session_created", "false")
    .with_fact("active_in_pipeline", "false")
    .with_fact("engine_adapter_integrated", "true");
    if !profiles.is_empty() {
        record = record.with_fact("profiles", profiles.join(","));
    }
    report.push(record);
}

pub(super) fn parse_vaapi_h264_profiles(output: &str) -> (Vec<String>, Vec<String>) {
    let mut encode = Vec::new();
    let mut decode = Vec::new();
    for line in output.lines().filter(|line| line.contains("VAProfileH264")) {
        let profile = line.split(':').next().unwrap_or(line).trim().to_owned();
        if line.contains("VAEntrypointEncSlice") && !encode.contains(&profile) {
            encode.push(profile.clone());
        }
        if line.contains("VAEntrypointVLD") && !decode.contains(&profile) {
            decode.push(profile);
        }
    }
    (encode, decode)
}

pub(super) fn run_bounded_command(program: &str, args: &[&str]) -> Result<Output, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start {program}: {error}"))?;
    let deadline = Instant::now() + CODEC_PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child
                    .wait_with_output()
                    .map_err(|error| format!("could not read {program} output: {error}"));
            }
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} probe exceeded its 3 second timeout"));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("could not poll {program}: {error}"));
            }
        }
    }
}

pub(super) fn command_output_text(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.stderr.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    let text = text.trim();
    if text.is_empty() {
        return format!(
            "process exited with status {} and no diagnostic output",
            output.status
        );
    }
    text.chars().take(512).collect()
}

fn kernel_release() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[cfg(feature = "test-fault-injection")]
pub mod hardware_codec_test_support {
    use super::parse_vaapi_h264_profiles;

    pub fn vaapi_h264_profiles(output: &str) -> (Vec<String>, Vec<String>) {
        parse_vaapi_h264_profiles(output)
    }
}
