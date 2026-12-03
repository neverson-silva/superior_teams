use std::{path::PathBuf, time::Duration};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use superiorteams_media_application::ports::{
    audio::{
        AudioCaptureSessionPort, AudioPlaybackPort, BufferedAudioPlaybackSessionPort,
        InterleavedAudioPlaybackSessionPort, MicrophoneCapturePort, SystemAudioCapturePort,
        TimedAudioCaptureSessionPort, TonePlaybackPort, TonePlaybackProfile,
        TonePlaybackSessionPort,
    },
    camera_video::{
        CameraCapturePort, CameraCaptureSessionPort, VideoFrameCaptureSessionPort,
        VideoSourceCapturePort,
    },
    screen_sharing::ScreenCaptureSnapshotPort,
    session::ManagedMediaSessionPort,
};
use superiorteams_media_core::{
    audio::AudioFormat,
    frame::{VideoFormat, VideoFrame},
};

use super::NativePlatformAdapters;
use crate::{
    LinuxPipeWireAudioBlock, LinuxPipeWireAudioCapture, LinuxPipeWireAudioMetrics,
    LinuxPipeWireAudioPlayback, LinuxPipeWireAudioPlaybackMetrics, LinuxPipeWireVideoCaptureResult,
    LinuxScreenCaptureResult, LinuxV4l2Capture, LinuxV4l2CaptureError, LinuxV4l2CaptureMetrics,
    PipeWireAudioPlaybackSubmitError, capture_pipewire_video, capture_portal_screencast,
    capture_portal_screencast_with_wayland_parent,
};

#[derive(Clone, Debug)]
pub struct LinuxCameraCaptureRequest {
    pub device_path: PathBuf,
    pub queue_capacity: usize,
}

impl CameraCapturePort for NativePlatformAdapters {
    type Request = LinuxCameraCaptureRequest;
    type Session = LinuxV4l2Capture;
    type Error = LinuxV4l2CaptureError;

    fn start_camera(&self, request: Self::Request) -> Result<Self::Session, Self::Error> {
        LinuxV4l2Capture::start(request.device_path, request.queue_capacity)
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
    type Buffer<'a> = crate::LinuxPipeWireAudioPlaybackBuffer<'a>;
    type AcquireError = PipeWireAudioPlaybackSubmitError;

    fn playback_format(&self) -> AudioFormat {
        AudioFormat::new(48_000, 2).expect("static PipeWire playback format is valid")
    }

    fn maximum_frames_per_buffer(&self) -> usize {
        crate::LinuxPipeWireAudioPlaybackBuffer::maximum_frames_per_channel_from_format()
    }

    fn try_acquire_buffer(&self) -> Result<Self::Buffer<'_>, Self::AcquireError> {
        LinuxPipeWireAudioPlayback::try_acquire_buffer(self)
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
        if channels != 2 {
            return Err(PipeWireAudioPlaybackSubmitError::IncompleteInterleavedFrame);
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
