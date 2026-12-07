use superiorteams_media_core::frame::VideoFrame;

use crate::ports::session::ManagedMediaSessionPort;

/// Opens a native screen stream for a source requested by the host.
pub trait ScreenCapturePort {
    type Request;
    type Session: ScreenCaptureSessionPort;
    type Error: std::error::Error + 'static;

    fn start_screen_capture(&self, request: Self::Request) -> Result<Self::Session, Self::Error>;
}

/// Polls a picker which the host already presented on its UI thread.
/// A successful selection starts the stream with the system's consent.
pub trait ScreenPickerCapturePort {
    type Request;
    type Session: ScreenCaptureSessionPort;
    type Error: std::error::Error + 'static;

    fn poll_screen_capture(
        &mut self,
        request: Self::Request,
    ) -> Result<Option<Self::Session>, Self::Error>;
}

/// Preserves native frame storage and error information, including a native
/// stream closing or recreating its resources after resize.
pub trait ScreenCaptureSessionPort: ManagedMediaSessionPort {
    type Source;

    fn try_next_screen_frame(&mut self) -> Result<Option<VideoFrame>, Self::Error>;
    fn source(&self) -> &Self::Source;
}

/// Optional pause/resume capability for screen capture adapters. This separate
/// port lets platforms without native pause support keep their existing
/// capture-session contract unchanged.
pub trait ScreenCapturePausePort: ScreenCaptureSessionPort {
    fn pause(&mut self) -> Result<(), Self::Error>;
    fn resume(&mut self) -> Result<(), Self::Error>;
}

/// Captures for a bounded interval and returns the most recent frames when
/// the operation finishes.
pub trait ScreenCaptureSnapshotPort<R> {
    type Output;
    type Error;

    fn capture_screen_snapshot(&self, request: R) -> Result<Self::Output, Self::Error>;
}
