use crate::ports::session::ManagedMediaSessionPort;
use superiorteams_media_core::frame::VideoFrame;

/// Starts the platform-native camera path using a platform-specific request.
/// The associated request preserves exact native format and device options.
pub trait CameraCapturePort {
    type Request;
    type Session: CameraCaptureSessionPort;
    type Error: std::error::Error + 'static;

    fn start_camera(&self, request: Self::Request) -> Result<Self::Session, Self::Error>;
}

/// Shared frame-delivery contract for native camera and screen streams.
/// Frames remain native resources inside `VideoFrame`; callers do not flatten
/// them to CPU buffers to cross this boundary.
pub trait VideoFrameCaptureSessionPort: ManagedMediaSessionPort {
    fn try_next_frame(&self) -> Option<VideoFrame>;
}

/// Marker for camera sessions. Kept separate from screen capture so future
/// camera-specific controls can be added without widening every video port.
pub trait CameraCaptureSessionPort: VideoFrameCaptureSessionPort {
    fn negotiated_format(&self) -> Option<&superiorteams_media_core::frame::VideoFormat> {
        None
    }
}

/// Runs the existing duration-bound video source probe independently of
/// camera device selection or screen-sharing consent.
pub trait VideoSourceCapturePort<R> {
    type Output;
    type Error;

    fn capture_video_source(&self, request: R) -> Result<Self::Output, Self::Error>;
}
