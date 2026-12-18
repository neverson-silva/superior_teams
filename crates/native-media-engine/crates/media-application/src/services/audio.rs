use std::{
    error::Error,
    fmt, thread,
    time::{Duration, Instant},
};

use superiorteams_media_core::session::InvalidSessionTransition;

use crate::{
    ports::{
        audio::{
            AudioCheckError, AudioCheckPort, AudioPlaybackPort, ConfiguredAudioPlaybackPort,
            MicrophoneCapturePort, SystemAudioCapturePort, TonePlaybackPort,
            TonePlaybackSessionPort,
        },
        call_audio::{
            CallAudioError, CallAudioPort, VoiceCallRouteLease, VoiceCapture, VoicePlayback,
            VoiceProcessingSettings,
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

    /// Starts output with a caller-selected sample rate and interleaved channel
    /// count when the platform adapter supports explicit format negotiation.
    pub fn start_playback_with_format(
        &self,
        session_id: impl Into<String>,
        request: P::Request,
        format: superiorteams_media_core::audio::AudioFormat,
    ) -> Result<ManagedMediaSession<P::Session>, AudioPlaybackStartError<P::Error>>
    where
        P: ConfiguredAudioPlaybackPort,
    {
        let native = self
            .playback
            .start_playback_with_format(request, format)
            .map_err(AudioPlaybackStartError::Adapter)?;
        ManagedMediaSession::from_started(session_id, native)
            .map_err(AudioPlaybackStartError::Lifecycle)
    }

    pub fn request_voice_capture_access(
        &self,
    ) -> Result<std::sync::mpsc::Receiver<bool>, CallAudioError>
    where
        M: CallAudioPort,
    {
        self.microphone.request_voice_capture_access()
    }

    /// Prepares a paired input/output route for a realtime call. Platform
    /// adapters may temporarily change device profiles (for example, a
    /// Bluetooth headset's voice profile); the returned lease must outlive
    /// both streams so those changes are restored only after playback and
    /// capture have stopped.
    pub fn prepare_voice_call_route(
        &self,
        input_id: Option<&str>,
        output_id: Option<&str>,
    ) -> Result<Option<Box<dyn VoiceCallRouteLease>>, CallAudioError>
    where
        M: CallAudioPort,
    {
        self.microphone
            .prepare_voice_call_route(input_id, output_id)
    }

    pub fn open_voice_capture(
        &self,
        device_id: Option<&str>,
        processing: VoiceProcessingSettings,
    ) -> Result<Box<dyn VoiceCapture>, CallAudioError>
    where
        M: CallAudioPort,
    {
        self.microphone.open_voice_capture(device_id, processing)
    }

    /// Opens platform system-output capture as bounded Opus voice packets.
    /// Native consent, capture and encoding remain inside the platform adapter.
    pub fn open_system_voice_capture(&self) -> Result<Box<dyn VoiceCapture>, CallAudioError>
    where
        M: CallAudioPort,
    {
        self.microphone.open_system_voice_capture()
    }

    pub fn open_voice_playback(
        &self,
        device_id: Option<&str>,
    ) -> Result<Box<dyn VoicePlayback>, CallAudioError>
    where
        P: CallAudioPort,
    {
        self.playback.open_voice_playback(device_id)
    }

    /// Checks the chosen endpoints on a host worker and reports only RMS levels.
    pub fn check_devices(
        &self,
        microphone: Option<&str>,
        speaker: Option<&str>,
        cancelled: impl Fn() -> bool,
        mut report_level: impl FnMut(f32) -> bool,
    ) -> Result<(), AudioCheckError>
    where
        M: AudioCheckPort,
    {
        use std::sync::mpsc::RecvTimeoutError;

        const TICK: Duration = Duration::from_millis(30);
        if cancelled() {
            return Ok(());
        }
        let permission = self.microphone.request_audio_check_permission()?;
        let permission_deadline = Instant::now() + Duration::from_secs(30);
        while !cancelled() {
            match permission.recv_timeout(TICK) {
                Ok(true) => break,
                Ok(false) => return Err(AudioCheckError::PermissionDenied),
                Err(RecvTimeoutError::Timeout) if Instant::now() < permission_deadline => continue,
                Err(error) => return Err(AudioCheckError::Backend(error.to_string())),
            }
        }
        if cancelled() {
            return Ok(());
        }

        let mut session = self.microphone.open_audio_check(microphone, speaker)?;
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline && !cancelled() {
            if let Some(level) = session.poll_level()?
                && !report_level(level)
            {
                return session.finish(false);
            }
            thread::sleep(TICK);
        }
        session.finish(!cancelled())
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
        self.play_tone(duration, request, None)
    }

    /// Plays a short chime or a distinguishable incoming call pulse.
    pub fn play_notification_tone(&self, ring: bool, request: P::Request) -> Result<(), String>
    where
        P: TonePlaybackPort,
    {
        self.play_tone(
            Duration::from_millis(if ring { 620 } else { 240 }),
            request,
            Some(ring),
        )
        .map(|_| ())
    }

    fn play_tone(
        &self,
        duration: Duration,
        request: P::Request,
        notification: Option<bool>,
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
        let mut frame_index = 0_u64;
        let channels = usize::from(profile.channels);
        let mut generate_tone = |samples: &mut [f32]| {
            for frame in 0..profile.frames_per_block {
                let time = frame_index as f32 / profile.sample_rate_hz as f32;
                let (frequency, gain) = match notification {
                    None => (440.0, 1.0),
                    Some(ring) => {
                        let pulse = if ring { 0.31 } else { 0.12 };
                        let age = time % pulse;
                        let envelope = (age / 0.012).min(1.) * ((pulse - age) / 0.05).clamp(0., 1.);
                        let frequency = match (ring, time < pulse) {
                            (true, true) => 520.0,
                            (true, false) => 660.0,
                            (false, true) => 740.0,
                            (false, false) => 990.0,
                        };
                        (frequency, envelope * 0.65)
                    }
                };
                let sample = phase.sin() * profile.amplitude * gain;
                frame_index += 1;
                for channel in 0..channels {
                    samples[frame * channels + channel] = sample;
                }
                phase += std::f32::consts::TAU * frequency / profile.sample_rate_hz as f32;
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
        // Priming fills the bounded queue immediately. Resume the producer
        // shortly after priming so it can replace blocks as playback consumes
        // them; waiting until `priming_blocks * block_period` would let the
        // entire primed queue drain before streaming submissions begin.
        next_submit = Instant::now() + profile.block_period;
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
