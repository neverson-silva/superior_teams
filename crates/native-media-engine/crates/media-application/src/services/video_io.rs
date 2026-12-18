use crate::ports::video_io::{
    MAX_VIDEO_PREVIEW_PIXELS, RealtimeVideoDecoder, RealtimeVideoEncoder, VideoCaptureRequest,
    VideoCaptureSession, VideoIoError, VideoIoPort, VideoPreviewFrame, VideoPreviewProcessor,
    VideoSourceInfo, video_preview_pixels,
};
use std::sync::Arc;
use superiorteams_media_core::{
    codec::{EncodedVideoStreamConfig, HardwareAccelerationPolicy, VideoEncoderConfig},
    frame::VideoFrame,
};

/// Coordinates realtime video pipelines without exposing platform adapters to
/// callers. Source and codec sessions remain owned by the adapter.
#[derive(Clone, Copy, Debug)]
pub struct VideoIoService<P> {
    port: P,
}

impl<P> VideoIoService<P> {
    pub fn new(port: P) -> Self {
        Self { port }
    }

    pub fn discover_cameras(&self) -> Result<Vec<VideoSourceInfo>, VideoIoError>
    where
        P: VideoIoPort,
    {
        self.port.discover_cameras()
    }

    pub fn discover_screen_sources(&self) -> Result<Vec<VideoSourceInfo>, VideoIoError>
    where
        P: VideoIoPort,
    {
        self.port.discover_screen_sources()
    }

    pub fn start_capture(
        &self,
        request: VideoCaptureRequest,
    ) -> Result<Box<dyn VideoCaptureSession>, VideoIoError>
    where
        P: VideoIoPort,
    {
        self.port.start_capture(request)
    }

    pub fn copy_for_preview(&self, frame: &VideoFrame) -> Result<VideoPreviewFrame, VideoIoError>
    where
        P: VideoIoPort,
    {
        let format = &frame.metadata().format;
        if format.width == 0 || format.height == 0 {
            return Err(VideoIoError::InvalidRequest(
                "preview frame dimensions must be positive".into(),
            ));
        }
        if video_preview_pixels(format.width, format.height).is_none() {
            return Err(VideoIoError::InvalidRequest(format!(
                "preview frame dimensions {}x{} exceed the {MAX_VIDEO_PREVIEW_PIXELS} pixel preview limit",
                format.width, format.height
            )));
        }
        self.port.copy_for_preview(frame)
    }

    pub fn open_preview_processor(&self) -> Result<Box<dyn VideoPreviewProcessor>, VideoIoError>
    where
        P: VideoIoPort,
    {
        self.port.open_preview_processor()
    }

    pub fn open_encoder(
        &self,
        config: VideoEncoderConfig,
        first_frame: &VideoFrame,
        packet_queue_capacity: usize,
        max_packet_bytes: usize,
    ) -> Result<Box<dyn RealtimeVideoEncoder>, VideoIoError>
    where
        P: VideoIoPort,
    {
        self.port
            .open_encoder(config, first_frame, packet_queue_capacity, max_packet_bytes)
    }

    pub fn open_decoder(
        &self,
        stream_config: Arc<EncodedVideoStreamConfig>,
        acceleration: HardwareAccelerationPolicy,
        frame_queue_capacity: usize,
    ) -> Result<Box<dyn RealtimeVideoDecoder>, VideoIoError>
    where
        P: VideoIoPort,
    {
        self.port
            .open_decoder(stream_config, acceleration, frame_queue_capacity)
    }
}
