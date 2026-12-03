use std::{error::Error, fmt};

use superiorteams_media_core::session::InvalidSessionTransition;

use crate::{
    ports::screen_sharing::{
        ScreenCapturePort, ScreenCaptureSnapshotPort, ScreenPickerCapturePort,
    },
    services::session::ManagedMediaSession,
};

/// Coordinates existing native capture and Portal snapshot operations.
#[derive(Clone, Copy, Debug)]
pub struct ScreenSharingService<C, S> {
    capture: C,
    snapshot: S,
}

impl<C, S> ScreenSharingService<C, S> {
    pub fn new(capture: C, snapshot: S) -> Self {
        Self { capture, snapshot }
    }

    pub fn start_capture(
        &self,
        session_id: impl Into<String>,
        request: C::Request,
    ) -> Result<ManagedMediaSession<C::Session>, ScreenCaptureStartError<C::Error>>
    where
        C: ScreenCapturePort,
    {
        let native = self
            .capture
            .start_screen_capture(request)
            .map_err(ScreenCaptureStartError::Adapter)?;
        ManagedMediaSession::from_started(session_id, native)
            .map_err(ScreenCaptureStartError::Lifecycle)
    }

    pub fn capture_snapshot<R>(&self, request: R) -> Result<S::Output, S::Error>
    where
        S: ScreenCaptureSnapshotPort<R>,
    {
        self.snapshot.capture_screen_snapshot(request)
    }

    /// Polls a picker session created and driven by the host's native UI loop.
    /// The picker remains a call-time resource because it has UI-thread affinity.
    pub fn poll_screen_capture<P>(
        &self,
        picker: &mut P,
        session_id: impl Into<String>,
        request: P::Request,
    ) -> Result<Option<ManagedMediaSession<P::Session>>, ScreenCaptureStartError<P::Error>>
    where
        P: ScreenPickerCapturePort,
    {
        picker
            .poll_screen_capture(request)
            .map_err(ScreenCaptureStartError::Adapter)?
            .map(|capture| {
                ManagedMediaSession::from_started(session_id, capture)
                    .map_err(ScreenCaptureStartError::Lifecycle)
            })
            .transpose()
    }
}

pub type ManagedScreenCapture<S> = ManagedMediaSession<S>;

#[derive(Debug)]
pub enum ScreenCaptureStartError<E> {
    Adapter(E),
    Lifecycle(InvalidSessionTransition),
}

impl<E: fmt::Display> fmt::Display for ScreenCaptureStartError<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Adapter(error) => {
                write!(formatter, "screen capture adapter failed to start: {error}")
            }
            Self::Lifecycle(error) => fmt::Display::fmt(error, formatter),
        }
    }
}

impl<E: Error + 'static> Error for ScreenCaptureStartError<E> {}
