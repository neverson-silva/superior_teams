//! Application services and outbound ports for the standalone native media
//! engine. Services receive platform capabilities through constructor
//! injection; the composition root selects concrete adapters.

pub mod ports;
pub mod services;

pub use ports::audio::{
    AudioCaptureSessionPort, AudioPlaybackBufferPort, AudioPlaybackPort,
    BufferedAudioPlaybackSessionPort, ConfiguredAudioPlaybackPort,
    InterleavedAudioPlaybackSessionPort, MicrophoneCapturePort, SystemAudioCapturePort,
    TimedAudioCaptureSessionPort, TonePlaybackPort, TonePlaybackProfile, TonePlaybackSessionPort,
};
pub use ports::audio_decode::{
    AudioDecodePort, StreamingAudioDecoder, StreamingPacketAudioDecoder,
};
pub use ports::call_audio::{NoiseSuppression, VoiceCallRouteLease, VoiceProcessingSettings};
pub use ports::camera_video::{
    CameraCapturePort, CameraCaptureSessionPort, VideoFrameCaptureSessionPort,
    VideoSourceCapturePort,
};
pub use ports::foundation::{CapabilityDiscoveryPort, DeviceInventoryPort, PermissionPort};
pub use ports::gpu_video::{
    GpuVideoPort, NativeFrameImportPort, NativeFrameProcessingPort, VideoCompositorPort,
    VideoPresentationPort, VideoProcessingPort,
};
pub use ports::screen_sharing::{
    ScreenCapturePausePort, ScreenCapturePort, ScreenCaptureSessionPort, ScreenCaptureSnapshotPort,
    ScreenPickerCapturePort,
};
pub use ports::session::ManagedMediaSessionPort;
pub use ports::video_codec::{
    VideoDecoderPort, VideoDecoderSessionPort, VideoEncoderFramePoolPort, VideoEncoderPort,
    VideoEncoderSessionPort,
};
pub use ports::video_io::{
    MAX_VIDEO_PREVIEW_PIXELS, RealtimeVideoDecoder, RealtimeVideoEncoder, VideoBackgroundImage,
    VideoCaptureRequest, VideoCaptureSession, VideoIoError, VideoIoPort, VideoPreviewFrame,
    VideoPreviewPixelFormat, VideoPreviewProcessor, VideoProcessingSettings, VideoSourceId,
    VideoSourceInfo, VideoSourceKind, video_preview_pixels,
};
pub use services::audio::{
    AudioCaptureStartError, AudioPlaybackStartError, AudioService, ManagedAudioCapture,
};
pub use services::audio_decode::AudioDecodeService;
pub use services::camera::{CameraCaptureStartError, CameraService, ManagedCameraCapture};
pub use services::foundation::{DeviceService, DiagnosticsService, PermissionService};
pub use services::screen_sharing::{
    ManagedScreenAudioCapture, ManagedScreenCapture, ScreenAudioCaptureStartError,
    ScreenAudioCaptureStopError, ScreenAudioSnapshotCapture, ScreenAudioSnapshotError,
    ScreenCaptureStartError, ScreenSharingService,
};
pub use services::session::{
    ManagedMediaSession, ManagedMediaSessionControlError, ManagedMediaSessionStopError,
};
pub use services::video::VideoService;
pub use services::video_io::VideoIoService;
