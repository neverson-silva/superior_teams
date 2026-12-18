use std::{path::PathBuf, time::Duration};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use superiorteams_media_application::ports::foundation::{
    CameraAccess, MicrophoneAccess, PermissionPort,
};
use superiorteams_media_application::ports::{
    audio::{
        AudioCaptureSessionPort, AudioPlaybackBufferPort, AudioPlaybackPort,
        BufferedAudioPlaybackSessionPort, ConfiguredAudioPlaybackPort,
        InterleavedAudioPlaybackSessionPort, MicrophoneCapturePort, SystemAudioCapturePort,
        TimedAudioCaptureSessionPort, TonePlaybackPort, TonePlaybackProfile,
        TonePlaybackSessionPort,
    },
    camera_video::{
        CameraCapturePort, CameraCaptureSessionPort, VideoFrameCaptureSessionPort,
        VideoSourceCapturePort,
    },
    foundation::DeviceInventoryPort,
    screen_sharing::{
        ScreenCapturePausePort, ScreenCapturePort, ScreenCaptureSessionPort,
        ScreenCaptureSnapshotPort,
    },
    session::ManagedMediaSessionPort,
};
use superiorteams_media_core::{
    audio::AudioFormat,
    frame::{VideoFormat, VideoFrame},
};

use super::NativePlatformAdapters;
use crate::linux::LinuxV4l2CaptureModeRequest;
use crate::{
    LinuxCameraDeviceInfo, LinuxCameraPermissionRequest, LinuxMicrophonePermissionDecision,
    LinuxPipeWireAudioBlock, LinuxPipeWireAudioCapture, LinuxPipeWireAudioMetrics,
    LinuxPipeWireAudioPlayback, LinuxPipeWireAudioPlaybackBuffer,
    LinuxPipeWireAudioPlaybackMetrics, LinuxPipeWireVideoCaptureResult,
    LinuxPortalCameraCaptureRequest, LinuxPortalScreenCaptureRequest,
    LinuxPortalScreenCaptureSession, LinuxScreenCaptureError, LinuxScreenCaptureResult,
    LinuxV4l2Capture, LinuxV4l2CaptureError, LinuxV4l2CaptureMetrics,
    PipeWireAudioPlaybackSubmitError, PipeWireNode, capture_pipewire_video,
    capture_pipewire_video_with_camera_access, capture_portal_screencast,
    capture_portal_screencast_with_wayland_parent, discover_linux_pipewire_audio_sources,
    discover_v4l2_cameras, request_camera_access, start_portal_screen_capture,
};

#[derive(Clone, Debug)]
pub struct LinuxCameraCaptureRequest {
    pub device_path: PathBuf,
    pub queue_capacity: usize,
    /// Optional requested resolution, raw format, and frame rate.
    pub mode: Option<LinuxV4l2CaptureModeRequest>,
}

impl CameraCapturePort for NativePlatformAdapters {
    type Request = LinuxCameraCaptureRequest;
    type Session = LinuxV4l2Capture;
    type Error = LinuxV4l2CaptureError;

    fn start_camera(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        match request.mode {
            Some(mode) => {
                LinuxV4l2Capture::start_with_mode(request.device_path, request.queue_capacity, mode)
            }
            None => LinuxV4l2Capture::start(request.device_path, request.queue_capacity),
        }
    }
}

impl DeviceInventoryPort<CameraAccess> for NativePlatformAdapters {
    type Output = Vec<LinuxCameraDeviceInfo>;
    type Error = std::io::Error;

    fn discover_devices(&self, _: CameraAccess) -> Result<Self::Output, Self::Error> {
        discover_v4l2_cameras()
    }
}

impl DeviceInventoryPort<MicrophoneAccess> for NativePlatformAdapters {
    type Output = Vec<PipeWireNode>;
    type Error = String;

    fn discover_devices(&self, _: MicrophoneAccess) -> Result<Self::Output, Self::Error> {
        discover_linux_pipewire_audio_sources()
    }
}

impl PermissionPort<CameraAccess> for NativePlatformAdapters {
    type Decision = LinuxCameraPermissionRequest;
    type Error = std::io::Error;

    fn request_permission(&self, _: CameraAccess) -> Result<Self::Decision, Self::Error> {
        request_camera_access()
    }
}

impl PermissionPort<MicrophoneAccess> for NativePlatformAdapters {
    type Decision = LinuxMicrophonePermissionDecision;
    type Error = std::io::Error;

    fn request_permission(&self, _: MicrophoneAccess) -> Result<Self::Decision, Self::Error> {
        // Linux desktop audio has no app-facing XDG microphone permission
        // portal. PipeWire/WirePlumber evaluates access when a stream opens.
        Ok(LinuxMicrophonePermissionDecision::EnforcedWhenPipeWireStreamStarts)
    }
}

impl ManagedMediaSessionPort for LinuxV4l2Capture {
    type Metrics = LinuxV4l2CaptureMetrics;
    type Error = LinuxV4l2CaptureError;

    fn metrics(&self) -> Self::Metrics {
        LinuxV4l2Capture::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        LinuxV4l2Capture::stop(self)
    }
}

impl VideoFrameCaptureSessionPort for LinuxV4l2Capture {
    fn try_next_frame(&self) -> Option<VideoFrame> {
        LinuxV4l2Capture::try_next_frame(self)
    }
}

impl CameraCaptureSessionPort for LinuxV4l2Capture {
    fn negotiated_format(&self) -> Option<&VideoFormat> {
        Some(self.format())
    }
}

impl ScreenCapturePort for NativePlatformAdapters {
    type Request = LinuxPortalScreenCaptureRequest;
    type Session = LinuxPortalScreenCaptureSession;
    type Error = LinuxScreenCaptureError;

    fn start_screen_capture(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        start_portal_screen_capture(request).map_err(LinuxScreenCaptureError)
    }
}

impl ManagedMediaSessionPort for LinuxPortalScreenCaptureSession {
    type Metrics = crate::LinuxScreenCaptureMetrics;
    type Error = LinuxScreenCaptureError;

    fn metrics(&self) -> Self::Metrics {
        LinuxPortalScreenCaptureSession::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        LinuxPortalScreenCaptureSession::stop(self)
    }
}

impl ScreenCaptureSessionPort for LinuxPortalScreenCaptureSession {
    type Source = crate::LinuxScreenCaptureSource;

    fn source(&self) -> &Self::Source {
        LinuxPortalScreenCaptureSession::source(self)
    }

    fn try_next_screen_frame(&mut self) -> Result<Option<VideoFrame>, Self::Error> {
        LinuxPortalScreenCaptureSession::try_next_screen_frame(self)
    }
}

impl ScreenCapturePausePort for LinuxPortalScreenCaptureSession {
    fn pause(&mut self) -> Result<(), Self::Error> {
        LinuxPortalScreenCaptureSession::pause(self)
    }

    fn resume(&mut self) -> Result<(), Self::Error> {
        LinuxPortalScreenCaptureSession::resume(self)
    }
}

#[derive(Clone, Debug)]
pub struct LinuxPipeWireAudioCaptureRequest {
    pub target_object: String,
}

impl MicrophoneCapturePort for NativePlatformAdapters {
    type Request = LinuxPipeWireAudioCaptureRequest;
    type Session = LinuxPipeWireAudioCapture;
    type Error = String;

    fn start_microphone(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        LinuxPipeWireAudioCapture::start(&request.target_object)
    }
}

impl SystemAudioCapturePort for NativePlatformAdapters {
    type Request = LinuxPipeWireAudioCaptureRequest;
    type Session = LinuxPipeWireAudioCapture;
    type Error = String;

    fn start_system_audio(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        LinuxPipeWireAudioCapture::start_sink_monitor(&request.target_object)
    }
}

impl ManagedMediaSessionPort for LinuxPipeWireAudioCapture {
    type Metrics = LinuxPipeWireAudioMetrics;
    type Error = String;

    fn metrics(&self) -> Self::Metrics {
        LinuxPipeWireAudioCapture::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        LinuxPipeWireAudioCapture::stop(self)
    }
}

impl AudioCaptureSessionPort for LinuxPipeWireAudioCapture {
    type Block = LinuxPipeWireAudioBlock;

    fn format(&self) -> Option<AudioFormat> {
        let metrics = LinuxPipeWireAudioCapture::metrics(self);
        AudioFormat::new(metrics.sample_rate_hz, metrics.channels).ok()
    }

    fn try_next_block(&mut self) -> Option<Self::Block> {
        LinuxPipeWireAudioCapture::try_next_block(self)
    }
}

impl ScreenCaptureSnapshotPort<Duration> for NativePlatformAdapters {
    type Output = LinuxScreenCaptureResult;
    type Error = String;

    fn capture_screen_snapshot(&self, duration: Duration) -> Result<Self::Output, Self::Error> {
        capture_portal_screencast(duration)
    }
}

impl<W: HasWindowHandle + HasDisplayHandle> ScreenCaptureSnapshotPort<(Duration, &W)>
    for NativePlatformAdapters
{
    type Output = LinuxScreenCaptureResult;
    type Error = String;

    fn capture_screen_snapshot(
        &self,
        (duration, parent): (Duration, &W),
    ) -> Result<Self::Output, Self::Error> {
        capture_portal_screencast_with_wayland_parent(duration, parent)
    }
}

impl AudioPlaybackPort for NativePlatformAdapters {
    type Request = Option<String>;
    type Session = LinuxPipeWireAudioPlayback;
    type Error = String;

    fn start_playback(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        LinuxPipeWireAudioPlayback::start(request.as_deref())
    }
}

impl ConfiguredAudioPlaybackPort for NativePlatformAdapters {
    fn start_playback_with_format(
        &self,
        request: Self::Request,
        format: AudioFormat,
    ) -> Result<Self::Session, Self::Error> {
        LinuxPipeWireAudioPlayback::start_with_format(request.as_deref(), format)
    }
}

impl ManagedMediaSessionPort for LinuxPipeWireAudioPlayback {
    type Metrics = LinuxPipeWireAudioPlaybackMetrics;
    type Error = String;

    fn metrics(&self) -> Self::Metrics {
        LinuxPipeWireAudioPlayback::metrics(self)
    }

    fn stop(&mut self) -> Result<(), Self::Error> {
        LinuxPipeWireAudioPlayback::stop(self)
    }
}

impl InterleavedAudioPlaybackSessionPort for LinuxPipeWireAudioPlayback {
    type SubmitError = PipeWireAudioPlaybackSubmitError;

    fn try_submit_interleaved(&self, samples: &[f32]) -> Result<(), Self::SubmitError> {
        LinuxPipeWireAudioPlayback::try_submit_interleaved(self, samples)
    }

    fn finish_input(&self) {
        LinuxPipeWireAudioPlayback::finish_input(self)
    }
}

impl BufferedAudioPlaybackSessionPort for LinuxPipeWireAudioPlayback {
    type Buffer<'a> = LinuxPipeWireAudioPlaybackBuffer<'a>;
    type AcquireError = PipeWireAudioPlaybackSubmitError;

    fn playback_format(&self) -> AudioFormat {
        LinuxPipeWireAudioPlayback::format(self)
    }

    fn maximum_frames_per_buffer(&self) -> usize {
        LinuxPipeWireAudioPlaybackBuffer::maximum_frames_per_channel_from_format(
            LinuxPipeWireAudioPlayback::format(self),
        )
    }

    fn try_acquire_buffer(&self) -> Result<Self::Buffer<'_>, Self::AcquireError> {
        LinuxPipeWireAudioPlayback::try_acquire_buffer(self)
    }

    fn is_acquire_backpressure(error: &Self::AcquireError) -> bool {
        matches!(
            error,
            PipeWireAudioPlaybackSubmitError::BufferPoolEmpty
                | PipeWireAudioPlaybackSubmitError::QueueFull
        )
    }

    fn playback_frames_played(&self) -> u64 {
        LinuxPipeWireAudioPlayback::metrics(self).frames_played
    }
}

impl AudioPlaybackBufferPort for LinuxPipeWireAudioPlaybackBuffer<'_> {
    type SubmitError = PipeWireAudioPlaybackSubmitError;

    fn samples_mut(&mut self) -> &mut [f32] {
        LinuxPipeWireAudioPlaybackBuffer::samples_mut(self)
    }

    fn maximum_frames_per_channel(&self) -> usize {
        LinuxPipeWireAudioPlaybackBuffer::maximum_frames_per_channel(self)
    }

    fn submit(self, frames_per_channel: usize) -> Result<(), Self::SubmitError> {
        LinuxPipeWireAudioPlaybackBuffer::submit(self, frames_per_channel)
    }

    fn is_submit_backpressure(error: &Self::SubmitError) -> bool {
        matches!(
            error,
            PipeWireAudioPlaybackSubmitError::BufferPoolEmpty
                | PipeWireAudioPlaybackSubmitError::QueueFull
        )
    }
}

impl VideoSourceCapturePort<(Duration, &str)> for NativePlatformAdapters {
    type Output = LinuxPipeWireVideoCaptureResult;
    type Error = String;

    fn capture_video_source(
        &self,
        (duration, target): (Duration, &str),
    ) -> Result<Self::Output, Self::Error> {
        capture_pipewire_video(duration, target)
    }
}

impl VideoSourceCapturePort<LinuxPortalCameraCaptureRequest> for NativePlatformAdapters {
    type Output = LinuxPipeWireVideoCaptureResult;
    type Error = String;

    fn capture_video_source(
        &self,
        request: LinuxPortalCameraCaptureRequest,
    ) -> Result<Self::Output, Self::Error> {
        capture_pipewire_video_with_camera_access(request)
    }
}

impl TimedAudioCaptureSessionPort for LinuxPipeWireAudioCapture {
    fn next_block(&mut self, timeout: Duration) -> Result<Option<Self::Block>, Self::Error> {
        LinuxPipeWireAudioCapture::next_block(self, timeout)
    }
}

impl TonePlaybackPort for NativePlatformAdapters {
    fn tone_profile(&self) -> TonePlaybackProfile {
        crate::linux::tone_profile()
    }
}

impl TonePlaybackSessionPort for LinuxPipeWireAudioPlayback {
    fn is_backpressure(error: &Self::SubmitError) -> bool {
        matches!(
            error,
            PipeWireAudioPlaybackSubmitError::QueueFull
                | PipeWireAudioPlaybackSubmitError::BufferPoolEmpty
        )
    }

    fn playback_progress(&self) -> (u64, u64) {
        let metrics = self.metrics();
        (metrics.frames_played, metrics.frames_submitted)
    }

    fn try_submit_generated(
        &self,
        frames_per_channel: usize,
        channels: u16,
        generate: &mut dyn FnMut(&mut [f32]),
    ) -> Result<(), Self::SubmitError> {
        if channels != self.format().channels() {
            return Err(PipeWireAudioPlaybackSubmitError::ChannelCountMismatch);
        }
        let mut buffer = LinuxPipeWireAudioPlayback::try_acquire_buffer(self)?;
        let sample_count = frames_per_channel
            .checked_mul(usize::from(channels))
            .filter(|count| *count <= buffer.samples_mut().len())
            .ok_or(PipeWireAudioPlaybackSubmitError::BlockTooLarge)?;
        generate(&mut buffer.samples_mut()[..sample_count]);
        buffer.submit(frames_per_channel)
    }
}
