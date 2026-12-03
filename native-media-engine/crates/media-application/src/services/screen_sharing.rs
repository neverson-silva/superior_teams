use std::{error::Error, fmt};

use superiorteams_media_core::session::InvalidSessionTransition;

use crate::{
    ports::audio::{AudioCaptureSessionPort, SystemAudioCapturePort},
    ports::screen_sharing::{
        ScreenCapturePort, ScreenCaptureSnapshotPort, ScreenPickerCapturePort,
    },
    ports::session::ManagedMediaSessionPort,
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

    /// Starts screen capture and, when explicitly selected by the caller,
    /// system-audio capture as one share operation. If the second adapter
    /// fails, the already-started screen stream is stopped before returning.
    pub fn start_capture_with_system_audio<A>(
        &self,
        system_audio: &A,
        session_id: impl Into<String>,
        screen_request: C::Request,
        audio_request: A::Request,
    ) -> Result<
        ManagedScreenAudioCapture<C::Session, A::Session>,
        ScreenAudioCaptureStartError<
            C::Error,
            <C::Session as ManagedMediaSessionPort>::Error,
            A::Error,
        >,
    >
    where
        C: ScreenCapturePort,
        A: SystemAudioCapturePort,
    {
        let session_id = session_id.into();
        let screen = self
            .capture
            .start_screen_capture(screen_request)
            .map_err(ScreenAudioCaptureStartError::ScreenAdapter)?;
        let mut screen = ManagedMediaSession::from_started(format!("{session_id}:screen"), screen)
            .map_err(ScreenAudioCaptureStartError::ScreenLifecycle)?;

        let audio = match system_audio.start_system_audio(audio_request) {
            Ok(audio) => audio,
            Err(source) => {
                let cleanup = screen.stop().err();
                return Err(ScreenAudioCaptureStartError::AudioAdapter { source, cleanup });
            }
        };
        let audio =
            match ManagedMediaSession::from_started(format!("{session_id}:system-audio"), audio) {
                Ok(audio) => audio,
                Err(source) => {
                    let cleanup = screen.stop().err();
                    return Err(ScreenAudioCaptureStartError::AudioLifecycle { source, cleanup });
                }
            };

        Ok(ManagedScreenAudioCapture { screen, audio })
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

/// Two native streams owned by one explicit screen-sharing operation.
/// Screen and audio keep their native buffers and timestamps; this wrapper
/// adds only shared start/stop ownership and no sample or frame conversion.
pub struct ManagedScreenAudioCapture<S: ManagedMediaSessionPort, A: ManagedMediaSessionPort> {
    screen: ManagedMediaSession<S>,
    audio: ManagedMediaSession<A>,
}

impl<S: ManagedMediaSessionPort, A: ManagedMediaSessionPort> ManagedScreenAudioCapture<S, A> {
    pub fn screen(&self) -> &ManagedMediaSession<S> {
        &self.screen
    }

    pub fn screen_mut(&mut self) -> &mut ManagedMediaSession<S> {
        &mut self.screen
    }

    pub fn system_audio(&self) -> &ManagedMediaSession<A> {
        &self.audio
    }

    pub fn system_audio_mut(&mut self) -> &mut ManagedMediaSession<A> {
        &mut self.audio
    }
}

impl<S: ManagedMediaSessionPort, A: ManagedMediaSessionPort> ManagedScreenAudioCapture<S, A> {
    /// Stop both adapters even if the first stop fails, preserving both errors.
    pub fn stop(&mut self) -> Result<(), ScreenAudioCaptureStopError<S::Error, A::Error>> {
        let audio = self.audio.stop().err();
        let screen = self.screen.stop().err();
        if audio.is_some() || screen.is_some() {
            Err(ScreenAudioCaptureStopError { screen, audio })
        } else {
            Ok(())
        }
    }
}

impl<S, A> ManagedScreenAudioCapture<S, A>
where
    S: crate::ports::screen_sharing::ScreenCaptureSessionPort,
    A: AudioCaptureSessionPort,
{
    pub fn try_next_screen_frame(
        &mut self,
    ) -> Result<Option<superiorteams_media_core::frame::VideoFrame>, S::Error> {
        self.screen.try_next_screen_frame()
    }

    pub fn system_audio_format(&self) -> Option<superiorteams_media_core::audio::AudioFormat> {
        self.audio.format()
    }

    pub fn try_next_system_audio_block(&mut self) -> Option<A::Block> {
        self.audio.try_next_block()
    }
}

#[derive(Debug)]
pub enum ScreenAudioCaptureStartError<CE, SE, AE> {
    ScreenAdapter(CE),
    ScreenLifecycle(InvalidSessionTransition),
    AudioAdapter {
        source: AE,
        cleanup: Option<super::session::ManagedMediaSessionStopError<SE>>,
    },
    AudioLifecycle {
        source: InvalidSessionTransition,
        cleanup: Option<super::session::ManagedMediaSessionStopError<SE>>,
    },
}

impl<CE: fmt::Display, SE: fmt::Display, AE: fmt::Display> fmt::Display
    for ScreenAudioCaptureStartError<CE, SE, AE>
{
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ScreenAdapter(error) => {
                write!(formatter, "screen adapter failed to start: {error}")
            }
            Self::ScreenLifecycle(error) => fmt::Display::fmt(error, formatter),
            Self::AudioAdapter { source, cleanup } => {
                write!(formatter, "system-audio adapter failed to start: {source}")?;
                if let Some(cleanup) = cleanup {
                    write!(formatter, "; screen cleanup also failed: {cleanup}")?;
                }
                Ok(())
            }
            Self::AudioLifecycle { source, cleanup } => {
                write!(
                    formatter,
                    "system-audio lifecycle failed to start: {source}"
                )?;
                if let Some(cleanup) = cleanup {
                    write!(formatter, "; screen cleanup also failed: {cleanup}")?;
                }
                Ok(())
            }
        }
    }
}

impl<CE: Error + 'static, SE: Error + 'static, AE: Error + 'static> Error
    for ScreenAudioCaptureStartError<CE, SE, AE>
{
}

#[derive(Debug)]
pub struct ScreenAudioCaptureStopError<SE, AE> {
    pub screen: Option<super::session::ManagedMediaSessionStopError<SE>>,
    pub audio: Option<super::session::ManagedMediaSessionStopError<AE>>,
}

impl<SE: fmt::Display, AE: fmt::Display> fmt::Display for ScreenAudioCaptureStopError<SE, AE> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("one or more sharing streams failed to stop")?;
        if let Some(error) = &self.audio {
            write!(formatter, "; system audio: {error}")?;
        }
        if let Some(error) = &self.screen {
            write!(formatter, "; screen: {error}")?;
        }
        Ok(())
    }
}

impl<SE: Error + 'static, AE: Error + 'static> Error for ScreenAudioCaptureStopError<SE, AE> {}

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
