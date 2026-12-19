//! Platform-neutral capture and codec ports for realtime video pipelines.
//!
//! The application layer owns source selection and pipeline lifetime. Adapters
//! own device identifiers, native capture sessions, codec surfaces and their
//! cleanup.

use std::{error::Error, fmt, sync::Arc};

use superiorteams_media_core::{
    codec::{
        EncodedVideoPacket, EncodedVideoStreamConfig, HardwareAccelerationPolicy,
        VideoEncoderConfig,
    },
    frame::VideoFrame,
    processing::VideoProcessor,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VideoSourceKind {
    Camera,
    Display,
    Window,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VideoSourceInfo {
    /// Stable for the lifetime of the native device/window. Rediscover after a
    /// hot-plug or display topology change.
    pub id: String,
    pub name: String,
    pub kind: VideoSourceKind,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub available: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VideoSourceId {
    /// Resolve the operating system's default camera without requiring the
    /// caller to enumerate every camera first.
    DefaultCamera,
    Camera(String),
    Display(u32),
    Window(u32),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VideoCaptureRequest {
    pub source: VideoSourceId,
    pub frames_per_second: u32,
    pub queue_capacity: usize,
}

/// Platform-neutral image adjustment applied by a native realtime encoder.
/// `brightness` is a multiplicative exposure value; `1.0` preserves the input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoProcessingSettings {
    pub brightness: f32,
    /// Blend factor for a small native blur kernel. `0.0` disables the effect.
    pub soft_focus_strength: f32,
    /// Track a person and crop the camera frame around them when supported.
    pub auto_framing: bool,
    /// Segment the person and blur only the camera background when the
    /// platform adapter provides a native segmentation path.
    pub background_blur: bool,
}

impl Default for VideoProcessingSettings {
    fn default() -> Self {
        Self {
            brightness: 1.0,
            soft_focus_strength: 0.0,
            auto_framing: false,
            background_blur: false,
        }
    }
}

/// Decoded image payload passed across the media port. The macOS adapter
/// uploads it once per selection and retains the GPU texture for the session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VideoBackgroundImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

impl VideoBackgroundImage {
    pub fn new(width: u32, height: u32, rgba: Arc<[u8]>) -> Result<Self, VideoIoError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4));
        if width == 0 || height == 0 || expected != Some(rgba.len()) {
            return Err(VideoIoError::InvalidRequest(
                "invalid RGBA background image dimensions".into(),
            ));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }
}

/// Maximum pixel count permitted when copying or presenting a native video
/// frame as a CPU preview buffer (covers 4K UHD in either landscape or
/// portrait orientation).
pub const MAX_VIDEO_PREVIEW_PIXELS: usize = 3840 * 2160;

/// Returns the checked pixel count when `width` and `height` are positive and
/// do not exceed [`MAX_VIDEO_PREVIEW_PIXELS`].
pub fn video_preview_pixels(width: u32, height: u32) -> Option<usize> {
    let pixels = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?;
    (1..=MAX_VIDEO_PREVIEW_PIXELS)
        .contains(&pixels)
        .then_some(pixels)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VideoPreviewPixelFormat {
    Bgra8,
    I420,
}

/// CPU pixels copied only when a host must present an opaque native frame
/// through a surface that cannot import the adapter's native resource.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VideoPreviewFrame {
    pub format: VideoPreviewPixelFormat,
    pub width: u32,
    pub height: u32,
    pub chroma_width: u32,
    pub chroma_height: u32,
    pub pixels: Vec<u8>,
}

impl VideoPreviewFrame {
    /// Returns the expected packed byte length when dimensions, chroma plane
    /// geometry, and pixel count fit within [`MAX_VIDEO_PREVIEW_PIXELS`].
    pub fn expected_byte_len(&self) -> Option<usize> {
        let pixels = video_preview_pixels(self.width, self.height)?;
        match self.format {
            VideoPreviewPixelFormat::Bgra8 => pixels.checked_mul(4),
            VideoPreviewPixelFormat::I420 => {
                let width = usize::try_from(self.width).ok()?;
                let height = usize::try_from(self.height).ok()?;
                let expected_chroma_width = width.div_ceil(2);
                let expected_chroma_height = height.div_ceil(2);
                if usize::try_from(self.chroma_width).ok()? != expected_chroma_width
                    || usize::try_from(self.chroma_height).ok()? != expected_chroma_height
                {
                    return None;
                }
                let chroma_len = expected_chroma_width.checked_mul(expected_chroma_height)?;
                pixels.checked_add(chroma_len.checked_mul(2)?)
            }
        }
    }
}

/// Stateful adapter-owned processing for a local preview. Implementations can
/// retain GPU pipelines, bounded surfaces, and temporal segmentation state
/// across frames instead of rebuilding them for every UI update.
pub trait VideoPreviewProcessor {
    fn set_background_image(
        &mut self,
        image: Option<Arc<VideoBackgroundImage>>,
    ) -> Result<(), VideoIoError> {
        if image.is_none() {
            Ok(())
        } else {
            Err(VideoIoError::Unavailable("image backgrounds"))
        }
    }
    fn process_for_preview(
        &mut self,
        frame: &VideoFrame,
        settings: VideoProcessingSettings,
    ) -> Result<VideoPreviewFrame, VideoIoError>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VideoIoError {
    Unavailable(&'static str),
    InvalidRequest(String),
    Adapter(String),
}

impl fmt::Display for VideoIoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(capability) => {
                write!(formatter, "{capability} is unavailable on this platform")
            }
            Self::InvalidRequest(detail) | Self::Adapter(detail) => formatter.write_str(detail),
        }
    }
}

impl Error for VideoIoError {}

/// A bounded camera, display, or window capture session.
pub trait VideoCaptureSession {
    fn try_next_frame(&mut self) -> Result<Option<VideoFrame>, VideoIoError>;
    fn stop(&mut self) -> Result<(), VideoIoError>;
}

/// Native encoder session used by realtime senders. Encoded packets retain
/// the adapter-owned storage until the transport releases them.
pub trait RealtimeVideoEncoder {
    fn stream_config(&self) -> Option<Arc<EncodedVideoStreamConfig>>;
    /// Applies a new average bitrate without recreating the encoder when the
    /// backend supports live rate-control updates.
    fn set_target_bitrate(&mut self, _bitrate_bps: u32) -> Result<(), VideoIoError> {
        Err(VideoIoError::Unavailable("live video encoder rate control"))
    }
    /// Requests an IDR/intra frame without replacing the encoder session.
    fn request_keyframe(&mut self) -> Result<(), VideoIoError> {
        Err(VideoIoError::Unavailable("live video encoder keyframes"))
    }
    /// Returns a retained view of the latest frame after adapter processing,
    /// when that same native frame can also be shown locally. Hosts choose
    /// whether to request/copy it; other adapters may omit it.
    fn latest_processed_frame(&self) -> Option<VideoFrame> {
        None
    }
    /// A recoverable processing issue that did not stop video encoding.
    fn take_processing_notice(&mut self) -> Option<String> {
        None
    }
    fn set_processing(&mut self, settings: VideoProcessingSettings) -> Result<(), VideoIoError> {
        if settings == VideoProcessingSettings::default() {
            Ok(())
        } else {
            Err(VideoIoError::Unavailable("realtime video processing"))
        }
    }
    fn set_background_image(
        &mut self,
        image: Option<Arc<VideoBackgroundImage>>,
    ) -> Result<(), VideoIoError> {
        if image.is_none() {
            Ok(())
        } else {
            Err(VideoIoError::Unavailable("image backgrounds"))
        }
    }
    fn encode(&mut self, frame: &VideoFrame) -> Result<(), VideoIoError>;
    fn try_next_packet(&self) -> Option<EncodedVideoPacket>;
    fn finish(&mut self) -> Result<(), VideoIoError>;
    /// Registers an external [`VideoProcessor`] (e.g. from `native-media-effects`)
    /// to process frames before encoding.
    fn set_video_processor(
        &mut self,
        _processor: Option<Box<dyn VideoProcessor>>,
    ) -> Result<(), VideoIoError> {
        Err(VideoIoError::Unavailable("external video processor"))
    }
}

/// Native decoder session. Decoded frames remain native surfaces where the
/// platform supports them.
pub trait RealtimeVideoDecoder {
    fn decode(&mut self, packet: &EncodedVideoPacket) -> Result<(), VideoIoError>;
    fn try_next_frame(&self) -> Option<VideoFrame>;
    fn finish(&mut self) -> Result<(), VideoIoError>;
}

/// Outbound hexagonal port for local video sources and codecs.
pub trait VideoIoPort {
    fn discover_cameras(&self) -> Result<Vec<VideoSourceInfo>, VideoIoError>;
    fn discover_screen_sources(&self) -> Result<Vec<VideoSourceInfo>, VideoIoError>;
    fn start_capture(
        &self,
        request: VideoCaptureRequest,
    ) -> Result<Box<dyn VideoCaptureSession>, VideoIoError>;
    fn copy_for_preview(&self, frame: &VideoFrame) -> Result<VideoPreviewFrame, VideoIoError>;
    fn open_preview_processor(&self) -> Result<Box<dyn VideoPreviewProcessor>, VideoIoError> {
        Err(VideoIoError::Unavailable("processed native video preview"))
    }
    fn open_encoder(
        &self,
        config: VideoEncoderConfig,
        first_frame: &VideoFrame,
        packet_queue_capacity: usize,
        max_packet_bytes: usize,
    ) -> Result<Box<dyn RealtimeVideoEncoder>, VideoIoError>;
    fn open_decoder(
        &self,
        stream_config: Arc<EncodedVideoStreamConfig>,
        acceleration: HardwareAccelerationPolicy,
        frame_queue_capacity: usize,
    ) -> Result<Box<dyn RealtimeVideoDecoder>, VideoIoError>;
}
