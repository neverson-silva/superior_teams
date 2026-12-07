use std::{error::Error, fmt};

use superiorteams_media_core::session::InvalidSessionTransition;

use crate::{ports::camera_video::CameraCapturePort, services::session::ManagedMediaSession};

/// Coordinates camera sessions while leaving device-specific negotiation and
/// frame ownership inside the native adapter.
#[derive(Clone, Copy, Debug)]
pub struct CameraService<C> {
    capture: C,
}

impl<C> CameraService<C> {
    pub fn new(capture: C) -> Self {
        Self { capture }
    }

    pub fn start_capture(
        &self,
        session_id: impl Into<String>,
        request: C::Request,
    ) -> Result<ManagedMediaSession<C::Session>, CameraCaptureStartError<C::Error>>
    where
        C: CameraCapturePort,
    {
        let native = self
            .capture
            .start_camera(request)
            .map_err(CameraCaptureStartError::Adapter)?;
        ManagedMediaSession::from_started(session_id, native)
            .map_err(CameraCaptureStartError::Lifecycle)
    }
}

pub type ManagedCameraCapture<S> = ManagedMediaSession<S>;

#[derive(Debug)]
pub enum CameraCaptureStartError<E> {
    Adapter(E),
    Lifecycle(InvalidSessionTransition),
}

impl<E: fmt::Display> fmt::Display for CameraCaptureStartError<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Adapter(error) => write!(formatter, "camera adapter failed to start: {error}"),
            Self::Lifecycle(error) => fmt::Display::fmt(error, formatter),
        }
    }
}

impl<E: Error + 'static> Error for CameraCaptureStartError<E> {}
