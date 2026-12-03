use superiorteams_media_core::session::{InvalidSessionTransition, MediaSession, SessionState};

use crate::ports::{
    audio::{
        AudioCaptureSessionPort, BufferedAudioPlaybackSessionPort,
        InterleavedAudioPlaybackSessionPort, TimedAudioCaptureSessionPort, TonePlaybackSessionPort,
    },
    camera_video::{CameraCaptureSessionPort, VideoFrameCaptureSessionPort},
    screen_sharing::ScreenCaptureSessionPort,
    session::ManagedMediaSessionPort,
};

/// Lifecycle tracking around an already-started, statically typed native
/// session. It introduces no frame/sample conversion or per-item dynamic
/// dispatch.
pub struct ManagedMediaSession<S: ManagedMediaSessionPort> {
    lifecycle: MediaSession,
    native: S,
}

impl<S: ManagedMediaSessionPort> ManagedMediaSession<S> {
    pub fn from_started(
        session_id: impl Into<String>,
        mut native: S,
    ) -> Result<Self, InvalidSessionTransition> {
        let mut lifecycle = MediaSession::new(session_id);
        if let Err(error) = lifecycle.transition(SessionState::Starting) {
            let _ = native.stop();
            return Err(error);
        }
        if let Err(error) = lifecycle.transition(SessionState::Running) {
            let _ = native.stop();
            return Err(error);
        }
        Ok(Self { lifecycle, native })
    }

    pub fn id(&self) -> &str {
        &self.lifecycle.id
    }

    pub fn state(&self) -> SessionState {
        self.lifecycle.state
    }

    pub fn metrics(&self) -> S::Metrics {
        self.native.metrics()
    }

    pub fn stop(&mut self) -> Result<(), ManagedMediaSessionStopError<S::Error>> {
        match self.lifecycle.state {
            SessionState::Stopped => return Ok(()),
            SessionState::Running | SessionState::Failed => {}
            state => {
                return Err(ManagedMediaSessionStopError::Lifecycle(
                    InvalidSessionTransition {
                        from: state,
                        to: SessionState::Stopping,
                    },
                ));
            }
        }
        self.lifecycle
            .transition(SessionState::Stopping)
            .map_err(ManagedMediaSessionStopError::Lifecycle)?;
        match self.native.stop() {
            Ok(()) => self
                .lifecycle
                .transition(SessionState::Stopped)
                .map_err(ManagedMediaSessionStopError::Lifecycle),
            Err(error) => match self.lifecycle.fail(error.to_string()) {
                Ok(()) => Err(ManagedMediaSessionStopError::Adapter(error)),
                Err(lifecycle_error) => {
                    Err(ManagedMediaSessionStopError::Lifecycle(lifecycle_error))
                }
            },
        }
    }
}

impl<S: VideoFrameCaptureSessionPort> ManagedMediaSession<S> {
    /// Permit draining queued frames after stop, preserving adapter behavior.
    pub fn try_next_frame(&self) -> Option<superiorteams_media_core::frame::VideoFrame> {
        matches!(
            self.lifecycle.state,
            SessionState::Running | SessionState::Stopped
        )
        .then(|| self.native.try_next_frame())
        .flatten()
    }
}

impl<S: AudioCaptureSessionPort> ManagedMediaSession<S> {
    pub fn format(&self) -> Option<superiorteams_media_core::audio::AudioFormat> {
        self.native.format()
    }

    pub fn try_next_block(&mut self) -> Option<S::Block> {
        matches!(
            self.lifecycle.state,
            SessionState::Running | SessionState::Stopped
        )
        .then(|| self.native.try_next_block())
        .flatten()
    }
}

impl<S: ManagedMediaSessionPort> Drop for ManagedMediaSession<S> {
    fn drop(&mut self) {
        if self.lifecycle.state != SessionState::Stopped {
            let _ = self.stop();
        }
    }
}

#[derive(Debug)]
pub enum ManagedMediaSessionStopError<E> {
    Adapter(E),
    Lifecycle(InvalidSessionTransition),
}

impl<E: std::fmt::Display> std::fmt::Display for ManagedMediaSessionStopError<E> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Adapter(error) => {
                write!(formatter, "native media session failed to stop: {error}")
            }
            Self::Lifecycle(error) => std::fmt::Display::fmt(error, formatter),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for ManagedMediaSessionStopError<E> {}

impl<S: ScreenCaptureSessionPort> ManagedMediaSession<S> {
    pub fn screen_source(&self) -> &S::Source {
        self.native.source()
    }

    pub fn try_next_screen_frame(
        &mut self,
    ) -> Result<Option<superiorteams_media_core::frame::VideoFrame>, S::Error> {
        self.native.try_next_screen_frame()
    }
}

impl<S: BufferedAudioPlaybackSessionPort> ManagedMediaSession<S> {
    pub fn playback_format(&self) -> superiorteams_media_core::audio::AudioFormat {
        self.native.playback_format()
    }

    pub fn maximum_frames_per_buffer(&self) -> usize {
        self.native.maximum_frames_per_buffer()
    }

    pub fn try_acquire_buffer(&self) -> Result<S::Buffer<'_>, S::AcquireError> {
        self.native.try_acquire_buffer()
    }
}

impl<S: InterleavedAudioPlaybackSessionPort> ManagedMediaSession<S> {
    pub fn try_submit_interleaved(&self, samples: &[f32]) -> Result<(), S::SubmitError> {
        self.native.try_submit_interleaved(samples)
    }

    pub fn finish_input(&self) {
        self.native.finish_input()
    }
}

impl<S: TimedAudioCaptureSessionPort> ManagedMediaSession<S> {
    pub fn next_audio_block(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<Option<S::Block>, S::Error> {
        self.native.next_block(timeout)
    }
}

impl<S: CameraCaptureSessionPort> ManagedMediaSession<S> {
    pub fn negotiated_camera_format(
        &self,
    ) -> Option<&superiorteams_media_core::frame::VideoFormat> {
        self.native.negotiated_format()
    }
}

impl<S: TonePlaybackSessionPort> ManagedMediaSession<S> {
    pub(crate) fn try_submit_generated(
        &self,
        frames_per_channel: usize,
        channels: u16,
        generate: &mut dyn FnMut(&mut [f32]),
    ) -> Result<(), S::SubmitError> {
        self.native
            .try_submit_generated(frames_per_channel, channels, generate)
    }

    pub(crate) fn playback_progress(&self) -> (u64, u64) {
        self.native.playback_progress()
    }
}
