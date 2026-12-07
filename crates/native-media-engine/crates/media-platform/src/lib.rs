//! Native runtime adapters, selected for the host operating system.

use superiorteams_media_core::capability::CapabilityReport;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
use superiorteams_media_core::capability::{CapabilityRecord, EvidenceLevel, ResourceKind};

mod adapters;
pub mod linux_model;

pub use adapters::NativePlatformAdapters;
#[cfg(target_os = "linux")]
pub use adapters::{LinuxCameraCaptureRequest, LinuxPipeWireAudioCaptureRequest};
#[cfg(target_os = "macos")]
pub use adapters::{
    MacCameraCaptureRequest, MacMetalCoreVideoOutputRequest, MacScreenCaptureRequest,
    MacVideoDecoderRequest, MacVideoEncoderInputRoute, MacVideoEncoderRequest,
};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(all(target_os = "linux", feature = "test-fault-injection"))]
pub use linux::ffmpeg_h264_test_support;
#[cfg(all(target_os = "linux", feature = "test-fault-injection"))]
pub use linux::hardware_codec_test_support;
#[cfg(all(target_os = "linux", feature = "test-fault-injection"))]
pub use linux::permission_test_support;
#[cfg(all(target_os = "linux", feature = "test-fault-injection"))]
pub use linux::screencast_test_support;
#[cfg(all(target_os = "linux", feature = "test-fault-injection"))]
pub use linux::v4l2_test_support;
#[cfg(all(target_os = "linux", feature = "test-fault-injection"))]
pub use linux::video_capture_test_support;
#[cfg(all(target_os = "linux", feature = "test-fault-injection"))]
pub use linux::vulkan_dmabuf_test_support;
#[cfg(all(target_os = "linux", feature = "test-fault-injection"))]
pub use linux::vulkan_video_test_support;
#[cfg(target_os = "linux")]
pub use linux::{
    LinuxCameraAccessGrant, LinuxCameraDeviceAccess, LinuxCameraDeviceInfo,
    LinuxCameraPermissionOutcome, LinuxCameraPermissionRequest, LinuxDmaBufPlaneDescriptor,
    LinuxMicrophonePermissionDecision, LinuxPipeWireAudioBlock, LinuxPipeWireAudioCapture,
    LinuxPipeWireAudioMetrics, LinuxPipeWireAudioPlayback, LinuxPipeWireAudioPlaybackBuffer,
    LinuxPipeWireAudioPlaybackMetrics, LinuxPipeWireNativeVideoFrame,
    LinuxPipeWireVideoCaptureMetrics, LinuxPipeWireVideoCaptureResult,
    LinuxPipeWireVideoFrameFailureStage, LinuxPortalCameraCaptureRequest,
    LinuxPortalNativeVideoFrame, LinuxPortalScreenCaptureRequest, LinuxPortalScreenCaptureSession,
    LinuxPortalSourceKind, LinuxPortalSourceSelection, LinuxScreenCaptureError,
    LinuxScreenCaptureMetrics, LinuxScreenCaptureResult, LinuxScreenCaptureSource,
    LinuxV4l2Capture, LinuxV4l2CaptureError, LinuxV4l2CaptureMetrics, LinuxV4l2CaptureModeRequest,
    LinuxV4l2FailureClass, LinuxV4l2NativeVideoFrame, LinuxV4l2NegotiatedMode,
    LinuxVideoCodecBackend, LinuxVideoCodecMetrics, LinuxVideoDecoder, LinuxVideoDecoderMetrics,
    LinuxVideoDecoderRequest, LinuxVideoEncoder, LinuxVideoEncoderError, LinuxVideoEncoderRequest,
    LinuxVulkanCompositionMetrics, LinuxVulkanCompositionRect, LinuxVulkanCompositionSubmission,
    LinuxVulkanCompositionTile, LinuxVulkanDmaBufImage, LinuxVulkanDmaBufImporter,
    LinuxVulkanVideoProcessRequest, LinuxVulkanVideoProcessSubmission, LinuxVulkanVideoProcessor,
    LinuxVulkanVideoProcessorMetrics, PipeWireAudioPlaybackSubmitError, PipeWireBufferDataCounts,
    PipeWireGraphTime, PipeWireMemoryType, PipeWireTimestampSource, PipeWireVideoFrameError,
    capture_pipewire_audio, capture_pipewire_system_audio, capture_pipewire_video,
    capture_pipewire_video_with_camera_access, capture_portal_screencast,
    capture_portal_screencast_with_wayland_parent, capture_portal_window_screencast,
    classify_linux_v4l2_failure, classify_pipewire_memory_type, copy_pipewire_packed_video_frame,
    copy_pipewire_video_frame, discover_linux_pipewire_audio_sources, discover_v4l2_cameras,
    linux_v4l2_colorimetry, linux_v4l2_multiplanar_video_format, linux_v4l2_video_format,
    preferred_linux_v4l2_fourcc, request_camera_access, resolve_pipewire_audio_timestamp,
    resolve_pipewire_capture_timestamp, resolve_pipewire_timestamp,
    resolve_pipewire_timestamp_with_clock, start_portal_screen_capture,
};
#[cfg(target_os = "macos")]
pub use macos::{
    ImportedMetalFrame, ImportedMetalPixelFormat, ImportedMetalPlane, MacAudioBlock,
    MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureConfigError, MacAudioCaptureError,
    MacAudioCaptureMetrics, MacAudioDevice, MacAudioDirection, MacAudioPlayback,
    MacAudioPlaybackBuffer, MacAudioPlaybackBufferUnavailable, MacAudioPlaybackConfig,
    MacAudioPlaybackConfigError, MacAudioPlaybackError, MacAudioPlaybackMetrics,
    MacAudioPlaybackSubmitError, MacCameraCapture, MacCameraCaptureError, MacCameraCaptureMetrics,
    MacCameraDeviceInfo, MacCameraFormatInfo, MacCameraFormatRequest, MacCameraFrameRateRange,
    MacCoreVideoFrameError, MacCoreVideoOutputPoolError, MacCoreVideoPixelBuffer,
    MacMetalCompositionDiagnosticReport, MacMetalCompositionMetrics, MacMetalCompositionRect,
    MacMetalCompositionSubmission, MacMetalCompositionTile, MacMetalDiagnosticReport,
    MacMetalDrawable, MacMetalFrameImportError, MacMetalFrameImporter, MacMetalGpuTiming,
    MacMetalLayerPresenter, MacMetalOutputStorage, MacMetalOutputTexture,
    MacMetalPresentationSubmission, MacMetalRenderError, MacMetalResizeDiagnosticReport,
    MacMetalVideoMetrics, MacMetalVideoProcessError, MacMetalVideoProcessor,
    MacMetalVideoSubmission, MacMetalYuvConversion, MacMetalYuvConversionResolution,
    MacMetalYuvMatrix, MacMetalYuvRange, MacScreenApplication, MacScreenCapture,
    MacScreenCaptureConfig, MacScreenCaptureConfigError, MacScreenCaptureDynamicRange,
    MacScreenCaptureError, MacScreenCaptureMetrics, MacScreenCapturePicker, MacScreenCaptureTarget,
    MacScreenDisplay, MacScreenWindow, MacSystemAudioCapture, MacSystemAudioCaptureError,
    MacTimestampClockDomain, MacVideoDecoder, MacVideoDecoderError, MacVideoDecoderMetrics,
    MacVideoDecoderOutputPixelFormat, MacVideoEncoder, MacVideoEncoderError,
    MacVideoEncoderMetrics, discover_audio_devices, discover_cameras, discover_screen_displays,
    discover_screen_windows, request_camera_access, request_microphone_access,
    request_screen_capture_access, screen_capture_access_granted, screen_capture_hdr_is_supported,
    screen_content_picker_is_supported, wrap_core_video_pixel_buffer,
};
#[cfg(target_os = "windows")]
pub use windows::{
    MediaFoundationCameraCapture, MediaFoundationCameraCaptureConfig,
    MediaFoundationCameraCaptureError, MediaFoundationCameraCaptureMetrics,
    MediaFoundationCameraFrame, MediaFoundationCodecConfig, MediaFoundationCodecDirection,
    MediaFoundationCodecError, MediaFoundationCodecFrame, MediaFoundationCodecMetrics,
    MediaFoundationCodecOutput, MediaFoundationCodecPolicy, MediaFoundationCodecSession,
    MediaFoundationCodecType, MediaFoundationD3d11Buffer, MediaFoundationD3dDeviceManager,
    MediaFoundationD3dPolicy, MediaFoundationEncodedPacket, MediaFoundationMftSelection,
    MediaFoundationVideoFormatRequest, WindowsGraphicsCaptureConfig, WindowsGraphicsCaptureError,
    WindowsGraphicsCaptureFrameResource, WindowsGraphicsCaptureMetrics,
    WindowsGraphicsCapturePixelFormat, WindowsGraphicsCaptureSession, WindowsGraphicsCaptureTarget,
};
/// Query the current host without requesting capture permissions or opening a
/// media stream. This report is diagnostic; it never labels an advertised API
/// as active hardware.
pub fn collect_host_report() -> CapabilityReport {
    #[cfg(target_os = "linux")]
    {
        linux::collect_host_report()
    }

    #[cfg(target_os = "macos")]
    {
        macos::collect_host_report()
    }

    #[cfg(target_os = "windows")]
    {
        windows::collect_host_report()
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let mut report = CapabilityReport::new(std::env::consts::OS, std::env::consts::ARCH);
        report.push(
            CapabilityRecord::new(
                ResourceKind::Session,
                "platform-adapter",
                EvidenceLevel::Unknown,
                Some("native adapter for this operating system is not implemented yet"),
            )
            .with_fact("os", std::env::consts::OS)
            .with_fact("architecture", std::env::consts::ARCH),
        );
        for (resource, backend) in [
            (ResourceKind::Camera, "native-camera"),
            (ResourceKind::Microphone, "native-audio"),
            (ResourceKind::SystemAudio, "native-system-audio"),
            (ResourceKind::ScreenCapture, "native-screen-capture"),
            (ResourceKind::Gpu, "native-gpu"),
            (ResourceKind::VideoEncoder, "native-encoder"),
            (ResourceKind::VideoDecoder, "native-decoder"),
            (ResourceKind::SharedFrame, "native-frame-sharing"),
            (ResourceKind::Compositor, "native-compositor"),
        ] {
            report.push(CapabilityRecord::new(
                resource,
                backend,
                EvidenceLevel::Unknown,
                Some("platform adapter has not probed this resource yet"),
            ));
        }
        report
    }
}

/// Parse a desktop environment string as a diagnostic hint only. A caller
/// must not use this value as evidence that the compositor or its APIs work.
pub fn linux_desktop_hint(value: Option<&str>) -> Desktop {
    let value = value.unwrap_or_default().to_ascii_lowercase();
    if value.contains("gnome") || value.contains("unity") {
        Desktop::Gnome
    } else if value.contains("kde") || value.contains("plasma") {
        Desktop::Kde
    } else if value.contains("sway") || value.contains("wlroots") || value.contains("hyprland") {
        Desktop::Wlroots
    } else if value.trim().is_empty() {
        Desktop::Unknown
    } else {
        Desktop::Other
    }
}

/// Classify the server identity returned by a successful PulseAudio-protocol
/// query. An unrecognized compatible server stays explicitly generic.
pub fn classify_linux_pulse_server(
    server_name: Option<&str>,
    server_version: Option<&str>,
) -> AudioServer {
    let identity = format!(
        "{} {}",
        server_name.unwrap_or_default(),
        server_version.unwrap_or_default()
    )
    .to_ascii_lowercase();
    if identity.contains("pipewire") {
        AudioServer::PipeWirePulse
    } else if identity.contains("pulseaudio") || identity.contains("pulse audio") {
        AudioServer::PulseAudio
    } else {
        AudioServer::PulseCompatible
    }
}

/// Resolve PCI vendor identifiers reported by Vulkan without claiming that a
/// particular vendor has a usable media encoder or decoder.
pub fn classify_linux_vulkan_vendor(vendor_id: u32) -> &'static str {
    match vendor_id {
        0x1002 | 0x1022 => "AMD",
        0x10de => "NVIDIA",
        0x8086 => "Intel",
        0x13b5 => "Arm",
        0x5143 => "Qualcomm",
        0x1010 => "ImgTec",
        0x10005 => "Mesa",
        0x1ae0 => "Google",
        _ => "Unknown",
    }
}

/// Select the Linux audio server by a tested runtime priority. ALSA is only a
/// fallback when a hardware card was enumerated, not merely because the ALSA
/// library or a virtual `null` PCM plugin is installed.
pub fn select_linux_audio_backend(
    pipewire_native: bool,
    pulse_backend: Option<AudioServer>,
    jack_server: bool,
    alsa_hardware_card: bool,
) -> Option<AudioServer> {
    if pipewire_native {
        Some(AudioServer::PipeWireNative)
    } else if pulse_backend.is_some() {
        pulse_backend
    } else if jack_server {
        Some(AudioServer::Jack)
    } else if alsa_hardware_card {
        Some(AudioServer::Alsa)
    } else {
        None
    }
}

pub use linux_model::{
    AudioProbe, AudioServer, CameraProbe, CompositorProbe, Desktop, GpuProbe, LinuxMediaProfile,
    LinuxRuntimeSnapshot, LinuxScreenCaptureBackend, LinuxSession, MAX_PIPEWIRE_VIDEO_RECOVERIES,
    PipeWireNode, PipeWireRecoveryAction, PipeWireServerIdentity, PipeWireStreamLifecycle,
    PipeWireStreamState, PipeWireVideoRecoveryAction, PortalBackend, PortalBackendCandidate,
    PortalCaptureFailureStage, PortalCaptureOutcome, Probe, build_report, choose_pipewire_recovery,
    choose_pipewire_video_recovery, classify_linux_compositor, classify_session,
    select_linux_media_profile, select_screencast_portal_backend,
};
