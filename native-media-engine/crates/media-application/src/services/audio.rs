use std::{
    error::Error,
    fmt, thread,
    time::{Duration, Instant},
};

use superiorteams_media_core::session::InvalidSessionTransition;

use crate::{
    ports::{
        audio::{
            AudioPlaybackPort, MicrophoneCapturePort, SystemAudioCapturePort, TonePlaybackPort,
            TonePlaybackSessionPort,
        },
        session::ManagedMediaSessionPort,
    },
    services::session::ManagedMediaSession,
};

/// Coordinates the existing microphone, system-audio and output workflows.
/// Native capture/playback details and callback ownership stay in adapters.
#[derive(Clone, Copy, Debug)]
pub struct AudioService<M, S, P> {
    microphone: M,
    system_audio: S,
    playback: P,
}

pub type ManagedAudioCapture<S> = ManagedMediaSession<S>;

impl<M, S, P> AudioService<M, S, P> {
    pub fn new(microphone: M, system_audio: S, playback: P) -> Self {
        Self {
            microphone,
            system_audio,
            playback,
        }
    }

    pub fn start_microphone_capture(
        &self,
        session_id: impl Into<String>,
        request: M::Request,
    ) -> Result<ManagedMediaSession<M::Session>, AudioCaptureStartError<M::Error>>
    where
        M: MicrophoneCapturePort,
    {
        let native = self
            .microphone
            .start_microphone(request)
            .map_err(AudioCaptureStartError::Adapter)?;
        ManagedMediaSession::from_started(session_id, native)
            .map_err(AudioCaptureStartError::Lifecycle)
    }

    pub fn start_system_audio_capture(
        &self,
        session_id: impl Into<String>,
        request: S::Request,
    ) -> Result<ManagedMediaSession<S::Session>, AudioCaptureStartError<S::Error>>
    where
        S: SystemAudioCapturePort,
    {
        let native = self
            .system_audio
            .start_system_audio(request)
            .map_err(AudioCaptureStartError::Adapter)?;
        ManagedMediaSession::from_started(session_id, native)
            .map_err(AudioCaptureStartError::Lifecycle)
    }

    pub fn start_playback(
        &self,
        session_id: impl Into<String>,
        request: P::Request,
    ) -> Result<ManagedMediaSession<P::Session>, AudioPlaybackStartError<P::Error>>
    where
        P: AudioPlaybackPort,
    {
        let native = self
            .playback
            .start_playback(request)
            .map_err(AudioPlaybackStartError::Adapter)?;
        ManagedMediaSession::from_started(session_id, native)
            .map_err(AudioPlaybackStartError::Lifecycle)
    }

    /// Runs the diagnostic tone workflow already used by the Lab.
    pub fn play_diagnostic_tone(
        &self,
        duration: Duration,
        request: P::Request,
    ) -> Result<<P::Session as ManagedMediaSessionPort>::Metrics, String>
    where
        P: TonePlaybackPort,
    {
        if duration.is_zero() {
            return Err("audio playback duration must be greater than zero".into());
        }

        let profile = self.playback.tone_profile();
        let mut session = self
            .start_playback("diagnostic-tone", request)
            .map_err(|error| match error {
                AudioPlaybackStartError::Adapter(error) => error.to_string(),
                AudioPlaybackStartError::Lifecycle(error) => error.to_string(),
            })?;
        let mut phase = 0.0_f32;
        let phase_step = std::f32::consts::TAU * 440.0 / profile.sample_rate_hz as f32;
        let channels = usize::from(profile.channels);
        let mut generate_tone = |samples: &mut [f32]| {
            for frame in 0..profile.frames_per_block {
                let sample = phase.sin() * profile.amplitude;
                for channel in 0..channels {
                    samples[frame * channels + channel] = sample;
                }
                phase += phase_step;
                if phase >= std::f32::consts::TAU {
                    phase -= std::f32::consts::TAU;
                }
            }
        };

        let deadline = Instant::now() + duration;
        let mut next_submit = Instant::now();
        for _ in 0..profile.priming_blocks {
            if next_submit >= deadline {
                break;
            }
            loop {
                match session.try_submit_generated(
                    profile.frames_per_block,
                    profile.channels,
                    &mut generate_tone,
                ) {
                    Ok(()) => break,
                    Err(error) if P::Session::is_backpressure(&error) => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) => return Err(error.to_string()),
                }
            }
            next_submit += profile.block_period;
        }
        while next_submit < deadline {
            if let Some(wait) = next_submit.checked_duration_since(Instant::now()) {
                thread::sleep(wait);
            }
            match session.try_submit_generated(
                profile.frames_per_block,
                profile.channels,
                &mut generate_tone,
            ) {
                Ok(()) => next_submit += profile.block_period,
                Err(error) if P::Session::is_backpressure(&error) => {
                    next_submit = Instant::now() + profile.block_period;
                }
                Err(error) => return Err(error.to_string()),
            }
        }

        session.finish_input();
        let drain_deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < drain_deadline {
            let (played, submitted) = session.playback_progress();
            if played >= submitted {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        session.stop().map_err(|error| error.to_string())?;
        let (played, submitted) = session.playback_progress();
        if played == 0 {
            return Err(format!(
                "{} playback produced no output frames",
                profile.backend_label
            ));
        }
        if played != submitted {
            return Err(format!(
                "{} playback stopped after emitting {played} of {submitted} submitted frames",
                profile.backend_label
            ));
        }
        Ok(session.metrics())
    }
}

#[derive(Debug)]
pub enum AudioCaptureStartError<E> {
    Adapter(E),
    Lifecycle(InvalidSessionTransition),
}

impl<E: fmt::Display> fmt::Display for AudioCaptureStartError<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Adapter(error) => write!(formatter, "audio adapter failed to start: {error}"),
            Self::Lifecycle(error) => fmt::Display::fmt(error, formatter),
        }
    }
}

impl<E: Error + 'static> Error for AudioCaptureStartError<E> {}

#[derive(Debug)]
pub enum AudioPlaybackStartError<E> {
    Adapter(E),
    Lifecycle(InvalidSessionTransition),
}

impl<E: fmt::Display> fmt::Display for AudioPlaybackStartError<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Adapter(error) => {
                write!(formatter, "audio playback adapter failed to start: {error}")
            }
            Self::Lifecycle(error) => fmt::Display::fmt(error, formatter),
        }
    }
}

impl<E: Error + 'static> Error for AudioPlaybackStartError<E> {}
