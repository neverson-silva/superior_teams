//! Outbound-port implementations backed by the current native platform.

use superiorteams_media_application::ports::foundation::CapabilityDiscoveryPort;
use superiorteams_media_core::capability::CapabilityReport;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_call_audio;
#[cfg(target_os = "linux")]
mod linux_video;
#[cfg(all(target_os = "linux", feature = "test-fault-injection"))]
pub use linux_video::test_support as linux_video_io_test_support;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// Zero-sized adapter set constructed by the `media-engine` composition root.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativePlatformAdapters;

mod audio_decode;

impl CapabilityDiscoveryPort for NativePlatformAdapters {
    fn collect_host_report(&self) -> CapabilityReport {
        super::collect_host_report()
    }
}

#[cfg(target_os = "linux")]
pub use linux::{LinuxCameraCaptureRequest, LinuxPipeWireAudioCaptureRequest};
#[cfg(target_os = "macos")]
pub use macos::{
    MacCameraCaptureRequest, MacMetalCoreVideoOutputRequest, MacScreenCaptureRequest,
    MacVideoDecoderRequest, MacVideoEncoderInputRoute, MacVideoEncoderRequest,
};

#[cfg(not(target_os = "macos"))]
mod audio_check_unavailable {
    use super::NativePlatformAdapters;
    use superiorteams_media_application::ports::audio::{
        AudioCheckError, AudioCheckPort, AudioCheckSession,
    };

    #[cfg(target_os = "windows")]
    use superiorteams_media_application::ports::foundation::{AudioEndpoints, DeviceInventoryPort};
    #[cfg(target_os = "windows")]
    use superiorteams_media_core::audio::AudioEndpoint;

    #[cfg(target_os = "windows")]
    impl DeviceInventoryPort<AudioEndpoints> for NativePlatformAdapters {
        type Output = Vec<AudioEndpoint>;
        type Error = AudioCheckError;

        fn discover_devices(&self, _: AudioEndpoints) -> Result<Self::Output, Self::Error> {
            Err(AudioCheckError::Unavailable)
        }
    }

    impl AudioCheckPort for NativePlatformAdapters {
        fn request_audio_check_permission(
            &self,
        ) -> Result<std::sync::mpsc::Receiver<bool>, AudioCheckError> {
            Err(AudioCheckError::Unavailable)
        }

        fn open_audio_check(
            &self,
            _: Option<&str>,
            _: Option<&str>,
        ) -> Result<Box<dyn AudioCheckSession>, AudioCheckError> {
            Err(AudioCheckError::Unavailable)
        }
    }
}

#[cfg(target_os = "windows")]
mod voice_unavailable {
    use super::NativePlatformAdapters;
    use superiorteams_media_application::ports::call_audio::{
        CallAudioError, CallAudioPort, VoiceCapture, VoicePlayback,
    };

    impl CallAudioPort for NativePlatformAdapters {
        fn request_voice_capture_access(
            &self,
        ) -> Result<std::sync::mpsc::Receiver<bool>, CallAudioError> {
            Err(CallAudioError::Unavailable)
        }

        fn open_voice_capture(
            &self,
            _: Option<&str>,
        ) -> Result<Box<dyn VoiceCapture>, CallAudioError> {
            Err(CallAudioError::Unavailable)
        }

        fn open_voice_playback(
            &self,
            _: Option<&str>,
        ) -> Result<Box<dyn VoicePlayback>, CallAudioError> {
            Err(CallAudioError::Unavailable)
        }
    }
}

#[cfg(target_os = "windows")]
mod video_io_unavailable {
    use super::NativePlatformAdapters;
    use std::sync::Arc;
    use superiorteams_media_application::ports::video_io::{
        VideoCaptureRequest, VideoCaptureSession, VideoIoError, VideoIoPort, VideoSourceInfo,
    };
    use superiorteams_media_core::codec::{
        EncodedVideoStreamConfig, HardwareAccelerationPolicy, VideoEncoderConfig,
    };
    use superiorteams_media_core::frame::VideoFrame;

    impl VideoIoPort for NativePlatformAdapters {
        fn discover_cameras(&self) -> Result<Vec<VideoSourceInfo>, VideoIoError> {
            Err(VideoIoError::Unavailable("realtime camera integration"))
        }

        fn discover_screen_sources(&self) -> Result<Vec<VideoSourceInfo>, VideoIoError> {
            Err(VideoIoError::Unavailable("realtime screen integration"))
        }

        fn start_capture(
            &self,
            _: VideoCaptureRequest,
        ) -> Result<Box<dyn VideoCaptureSession>, VideoIoError> {
            Err(VideoIoError::Unavailable("realtime video capture"))
        }

        fn copy_for_preview(
            &self,
            _: &VideoFrame,
        ) -> Result<superiorteams_media_application::ports::video_io::VideoPreviewFrame, VideoIoError>
        {
            Err(VideoIoError::Unavailable("native video preview conversion"))
        }

        fn open_encoder(
            &self,
            _: VideoEncoderConfig,
            _: &VideoFrame,
            _: usize,
            _: usize,
        ) -> Result<
            Box<dyn superiorteams_media_application::ports::video_io::RealtimeVideoEncoder>,
            VideoIoError,
        > {
            Err(VideoIoError::Unavailable("realtime video encoding"))
        }

        fn open_decoder(
            &self,
            _: Arc<EncodedVideoStreamConfig>,
            _: HardwareAccelerationPolicy,
            _: usize,
        ) -> Result<
            Box<dyn superiorteams_media_application::ports::video_io::RealtimeVideoDecoder>,
            VideoIoError,
        > {
            Err(VideoIoError::Unavailable("realtime video decoding"))
        }
    }
}
