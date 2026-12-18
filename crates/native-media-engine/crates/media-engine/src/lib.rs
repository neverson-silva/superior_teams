//! Public inbound API and composition root for the native media engine.

pub use superiorteams_media_platform::NativePlatformAdapters;

/// Architecture-neutral domain contracts used by the engine API.
pub use superiorteams_media_core as core;
/// Narrow native host integration surface for window, event-loop and
/// diagnostic code that must own OS-specific handles. Application services
/// remain available from the crate root and do not need this module.
pub mod host {
    pub use superiorteams_media_platform::linux_desktop_hint;
    pub mod linux_model {
        pub use superiorteams_media_platform::linux_model::{LinuxRuntimeSnapshot, build_report};
    }
    #[cfg(target_os = "linux")]
    pub use superiorteams_media_platform::{LinuxScreenCaptureResult, LinuxV4l2Capture};

    #[cfg(target_os = "macos")]
    pub use superiorteams_media_platform::{
        MacAudioPlaybackBufferUnavailable, MacAudioPlaybackSubmitError, MacCameraCapture,
        MacCameraCaptureError, MacCameraCaptureMetrics, MacCameraCaptureRequest,
        MacCameraDeviceInfo, MacCameraFormatRequest, MacMetalCoreVideoOutputRequest,
        MacMetalFrameImporter, MacMetalGpuTiming, MacMetalLayerPresenter,
        MacMetalPresentationSubmission, MacMetalVideoProcessError, MacMetalVideoProcessor,
        MacMetalVideoSubmission, MacMetalYuvConversion, MacMetalYuvConversionResolution,
        MacScreenCapture, MacScreenCapturePicker, MacScreenCaptureTarget, MacVideoEncoderRequest,
        discover_cameras,
    };
}

pub use superiorteams_media_application::ports::audio::AudioCheckError;
pub use superiorteams_media_application::ports::call_audio::{
    CallAudioError, CallAudioPort, MAX_OPUS_CALL_BYTES, NoiseSuppression, OPUS_CALL_FRAME_SAMPLES,
    OPUS_CLOCK_HZ, VoiceCallRouteLease, VoiceCapture, VoicePacket, VoicePlayback,
    VoiceProcessingSettings,
};
pub use superiorteams_media_application::ports::foundation::{
    AudioEndpoints, CameraAccess, MicrophoneAccess,
};
pub use superiorteams_media_application::{
    AudioCaptureSessionPort, AudioCaptureStartError, AudioDecodeService, AudioPlaybackBufferPort,
    AudioPlaybackPort, AudioPlaybackStartError, AudioService, BufferedAudioPlaybackSessionPort,
    CameraCapturePort, CameraCaptureSessionPort, CameraCaptureStartError, CameraService,
    CapabilityDiscoveryPort, ConfiguredAudioPlaybackPort, DeviceInventoryPort, DeviceService,
    DiagnosticsService, GpuVideoPort, InterleavedAudioPlaybackSessionPort,
    MAX_VIDEO_PREVIEW_PIXELS, ManagedAudioCapture, ManagedCameraCapture, ManagedMediaSession,
    ManagedMediaSessionControlError, ManagedMediaSessionPort, ManagedMediaSessionStopError,
    ManagedScreenAudioCapture, ManagedScreenCapture, MicrophoneCapturePort, NativeFrameImportPort,
    NativeFrameProcessingPort, PermissionPort, PermissionService, RealtimeVideoDecoder,
    RealtimeVideoEncoder, ScreenAudioCaptureStartError, ScreenAudioCaptureStopError,
    ScreenAudioSnapshotCapture, ScreenAudioSnapshotError, ScreenCapturePausePort,
    ScreenCapturePort, ScreenCaptureSessionPort, ScreenCaptureSnapshotPort,
    ScreenCaptureStartError, ScreenPickerCapturePort, ScreenSharingService, StreamingAudioDecoder,
    StreamingPacketAudioDecoder, SystemAudioCapturePort, TimedAudioCaptureSessionPort,
    TonePlaybackPort, TonePlaybackProfile, TonePlaybackSessionPort, VideoBackgroundImage,
    VideoCaptureRequest, VideoCaptureSession, VideoCompositorPort, VideoDecoderPort,
    VideoDecoderSessionPort, VideoEncoderFramePoolPort, VideoEncoderPort, VideoEncoderSessionPort,
    VideoFrameCaptureSessionPort, VideoIoError, VideoIoPort, VideoIoService, VideoPresentationPort,
    VideoPreviewFrame, VideoPreviewPixelFormat, VideoPreviewProcessor, VideoProcessingPort,
    VideoProcessingSettings, VideoService, VideoSourceCapturePort, VideoSourceId, VideoSourceInfo,
    VideoSourceKind, video_preview_pixels,
};
pub use superiorteams_media_core::audio::{
    AacAudioDecoderConfig, AudioDirection, AudioEndpoint, AudioFormat, AudioStreamInfo,
    StreamingAudioConverter,
};
pub use superiorteams_media_core::processing::{
    AudioProcessor, AudioRenderReferenceSink, ProcessorError, VideoProcessor,
};

/// Build the realtime capture/codec service for the current host. Device
/// access and codec ownership remain in the selected outbound adapter.
pub fn video_io() -> VideoIoService<NativePlatformAdapters> {
    VideoIoService::new(NativePlatformAdapters)
}

#[cfg(target_os = "linux")]
pub use superiorteams_media_platform::{
    LinuxCameraAccessGrant, LinuxCameraCaptureRequest, LinuxCameraDeviceAccess,
    LinuxCameraDeviceInfo, LinuxCameraPermissionOutcome, LinuxCameraPermissionRequest,
    LinuxMicrophonePermissionDecision, LinuxPipeWireAudioCaptureRequest,
    LinuxPipeWireAudioPlaybackConfig, LinuxPipeWireAudioPlaybackConfigError,
    LinuxPortalCameraCaptureRequest, LinuxPortalScreenCaptureRequest, LinuxPortalSourceSelection,
    LinuxScreenCaptureSource, LinuxV4l2CaptureModeRequest, LinuxV4l2NegotiatedMode,
    LinuxVideoCodecBackend, LinuxVideoCodecMetrics, LinuxVideoDecoder, LinuxVideoDecoderMetrics,
    LinuxVideoDecoderRequest, LinuxVideoEncoder, LinuxVideoEncoderRequest,
    LinuxVulkanCompositionMetrics, LinuxVulkanCompositionRect, LinuxVulkanCompositionSubmission,
    LinuxVulkanCompositionTile, LinuxVulkanDmaBufImporter, LinuxVulkanVideoProcessRequest,
    LinuxVulkanVideoProcessSubmission, LinuxVulkanVideoProcessor, LinuxVulkanVideoProcessorMetrics,
    capture_pipewire_video, capture_pipewire_video_with_camera_access,
    capture_portal_window_screencast, discover_linux_pipewire_audio_sources, discover_v4l2_cameras,
    linux_v4l2_colorimetry, request_camera_access, start_portal_screen_capture,
};
#[cfg(target_os = "macos")]
pub use superiorteams_media_platform::{
    MacAudioCaptureConfig, MacAudioPlaybackConfig, MacCameraCaptureRequest, MacScreenCaptureConfig,
    MacScreenCaptureDynamicRange, MacScreenCaptureRequest, MacVideoDecoderRequest,
    MacVideoEncoderInputRoute, MacVideoEncoderRequest, request_screen_capture_access,
    screen_capture_access_granted,
};

/// Public engine handle. A caller may independently assemble each application
/// service with its own outbound adapters, or use `with_adapters` as a compact
/// convenience when one adapter set implements all platform ports.
#[derive(Clone, Copy, Debug)]
pub struct MediaEngine<
    Devices = DeviceService<NativePlatformAdapters>,
    Permissions = PermissionService<NativePlatformAdapters>,
    Diagnostics = DiagnosticsService<NativePlatformAdapters>,
    Audio = AudioService<NativePlatformAdapters, NativePlatformAdapters, NativePlatformAdapters>,
    Camera = CameraService<NativePlatformAdapters>,
    Video = VideoService<
        NativePlatformAdapters,
        NativePlatformAdapters,
        NativePlatformAdapters,
        NativePlatformAdapters,
    >,
    ScreenSharing = ScreenSharingService<NativePlatformAdapters, NativePlatformAdapters>,
> {
    devices: Devices,
    permissions: Permissions,
    diagnostics: Diagnostics,
    audio: Audio,
    camera: Camera,
    video: Video,
    screen_sharing: ScreenSharing,
}

/// Concrete facade type returned by [`MediaEngine::for_host`].
pub type NativeMediaEngine = MediaEngine<
    DeviceService<NativePlatformAdapters>,
    PermissionService<NativePlatformAdapters>,
    DiagnosticsService<NativePlatformAdapters>,
    AudioService<NativePlatformAdapters, NativePlatformAdapters, NativePlatformAdapters>,
    CameraService<NativePlatformAdapters>,
    VideoService<
        NativePlatformAdapters,
        NativePlatformAdapters,
        NativePlatformAdapters,
        NativePlatformAdapters,
    >,
    ScreenSharingService<NativePlatformAdapters, NativePlatformAdapters>,
>;

impl NativeMediaEngine {
    /// Select the adapters compiled for the current target OS.
    pub fn for_host() -> Self {
        Self::with_adapters(NativePlatformAdapters)
    }

    /// Realtime camera/screen capture and codec sessions on the selected host.
    /// The returned service uses the same native adapter composition as this
    /// facade; OS handles remain inside that adapter.
    pub fn realtime_video_io(&self) -> VideoIoService<NativePlatformAdapters> {
        VideoIoService::new(NativePlatformAdapters)
    }

    /// Audio-file and encoded audio decoding on the selected host adapter.
    pub fn audio_assets(&self) -> AudioDecodeService<NativePlatformAdapters> {
        AudioDecodeService::new(NativePlatformAdapters)
    }
}

impl NativeMediaEngine {
    /// Build the service graph around explicitly injected outbound adapters.
    #[allow(clippy::type_complexity)]
    pub fn with_adapters<A: Clone>(
        adapters: A,
    ) -> MediaEngine<
        DeviceService<A>,
        PermissionService<A>,
        DiagnosticsService<A>,
        AudioService<A, A, A>,
        CameraService<A>,
        VideoService<A, A, A, A>,
        ScreenSharingService<A, A>,
    > {
        MediaEngine::from_services(
            DeviceService::new(adapters.clone()),
            PermissionService::new(adapters.clone()),
            DiagnosticsService::new(adapters.clone()),
            AudioService::new(adapters.clone(), adapters.clone(), adapters.clone()),
            CameraService::new(adapters.clone()),
            VideoService::new(
                adapters.clone(),
                adapters.clone(),
                adapters.clone(),
                adapters.clone(),
            ),
            ScreenSharingService::new(adapters.clone(), adapters),
        )
    }
}

impl<Devices, Permissions, Diagnostics, Audio, Camera, Video, ScreenSharing>
    MediaEngine<Devices, Permissions, Diagnostics, Audio, Camera, Video, ScreenSharing>
{
    /// Compose services from independent outbound adapters. This is the
    /// explicit composition point for hosts that replace only selected ports.
    pub fn from_services(
        devices: Devices,
        permissions: Permissions,
        diagnostics: Diagnostics,
        audio: Audio,
        camera: Camera,
        video: Video,
        screen_sharing: ScreenSharing,
    ) -> Self {
        Self {
            devices,
            permissions,
            diagnostics,
            audio,
            camera,
            video,
            screen_sharing,
        }
    }

    pub fn devices(&self) -> &Devices {
        &self.devices
    }

    pub fn permissions(&self) -> &Permissions {
        &self.permissions
    }

    pub fn diagnostics(&self) -> &Diagnostics {
        &self.diagnostics
    }

    pub fn audio(&self) -> &Audio {
        &self.audio
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    pub fn video(&self) -> &Video {
        &self.video
    }

    pub fn screen_sharing(&self) -> &ScreenSharing {
        &self.screen_sharing
    }
}
