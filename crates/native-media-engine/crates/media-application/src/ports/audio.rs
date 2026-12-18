use crate::ports::session::ManagedMediaSessionPort;
use superiorteams_media_core::audio::AudioFormat;

/// Bounded captured audio block exposed by a native capture session.
pub trait AudioCaptureSessionPort: ManagedMediaSessionPort {
    type Block;

    fn format(&self) -> Option<AudioFormat>;
    fn try_next_block(&mut self) -> Option<Self::Block>;
}

/// Opens a microphone capture session using a platform-native request.
pub trait MicrophoneCapturePort {
    type Request;
    type Session: AudioCaptureSessionPort;
    type Error: std::fmt::Debug + std::fmt::Display + 'static;

    fn start_microphone(&self, request: Self::Request) -> Result<Self::Session, Self::Error>;
}

/// Opens system-audio capture after the calling workflow has obtained consent.
pub trait SystemAudioCapturePort {
    type Request;
    type Session: AudioCaptureSessionPort;
    type Error: std::fmt::Debug + std::fmt::Display + 'static;

    fn start_system_audio(&self, request: Self::Request) -> Result<Self::Session, Self::Error>;
}

/// Opens an output stream. Buffer ownership and submission can differ between
/// native APIs, so the port retains the concrete session representation.
pub trait AudioPlaybackPort {
    type Request;
    type Session: ManagedMediaSessionPort;
    type Error: std::fmt::Debug + std::fmt::Display + 'static;

    fn start_playback(&self, request: Self::Request) -> Result<Self::Session, Self::Error>;
}

/// Playback adapters that accept an explicit client-side sample format.
/// Backends that derive their format from the selected device can keep using
/// [`AudioPlaybackPort`] until they expose equivalent configuration support.
pub trait ConfiguredAudioPlaybackPort: AudioPlaybackPort {
    fn start_playback_with_format(
        &self,
        request: Self::Request,
        format: AudioFormat,
    ) -> Result<Self::Session, Self::Error>;
}

/// Playback using buffers leased from the adapter's preallocated pool.
pub trait BufferedAudioPlaybackSessionPort: ManagedMediaSessionPort {
    type Buffer<'a>
    where
        Self: 'a;
    type AcquireError: std::fmt::Display;

    fn playback_format(&self) -> AudioFormat;
    fn maximum_frames_per_buffer(&self) -> usize;
    fn try_acquire_buffer(&self) -> Result<Self::Buffer<'_>, Self::AcquireError>;
    fn is_acquire_backpressure(error: &Self::AcquireError) -> bool;
    fn playback_frames_played(&self) -> u64;
}

/// A writable lease over one bounded native playback buffer.
pub trait AudioPlaybackBufferPort {
    type SubmitError: std::fmt::Display;

    fn samples_mut(&mut self) -> &mut [f32];
    fn maximum_frames_per_channel(&self) -> usize;
    fn submit(self, frames_per_channel: usize) -> Result<(), Self::SubmitError>;
    fn is_submit_backpressure(error: &Self::SubmitError) -> bool;
}

/// Playback using an interleaved block supplied by the caller.
pub trait InterleavedAudioPlaybackSessionPort: ManagedMediaSessionPort {
    type SubmitError;

    fn try_submit_interleaved(&self, samples: &[f32]) -> Result<(), Self::SubmitError>;
    fn finish_input(&self);
}

/// Native bounded wait with worker failures delivered to the caller.
pub trait TimedAudioCaptureSessionPort: AudioCaptureSessionPort {
    fn next_block(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<Option<Self::Block>, Self::Error>;
}

/// Pacing parameters for the existing interleaved output diagnostic.
pub struct TonePlaybackProfile {
    pub backend_label: &'static str,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub frames_per_block: usize,
    pub priming_blocks: usize,
    pub block_period: std::time::Duration,
    pub amplitude: f32,
}

pub trait TonePlaybackPort: AudioPlaybackPort<Session: TonePlaybackSessionPort> {
    fn tone_profile(&self) -> TonePlaybackProfile;
}

pub trait TonePlaybackSessionPort:
    InterleavedAudioPlaybackSessionPort<SubmitError: std::fmt::Display>
{
    fn is_backpressure(error: &Self::SubmitError) -> bool;
    fn playback_progress(&self) -> (u64, u64);

    /// Generate directly into an adapter-owned producer buffer when
    /// supported. The default preserves adapters that only accept slices.
    fn try_submit_generated(
        &self,
        frames_per_channel: usize,
        channels: u16,
        generate: &mut dyn FnMut(&mut [f32]),
    ) -> Result<(), Self::SubmitError> {
        let mut samples = vec![0.0; frames_per_channel * usize::from(channels)];
        generate(&mut samples);
        self.try_submit_interleaved(&samples)
    }
}

/// Host-specific operations for the local microphone and speaker check.
pub trait AudioCheckPort {
    fn request_audio_check_permission(
        &self,
    ) -> Result<std::sync::mpsc::Receiver<bool>, AudioCheckError>;

    /// The session owns its resources and must release them if dropped early.
    fn open_audio_check(
        &self,
        microphone: Option<&str>,
        speaker: Option<&str>,
    ) -> Result<Box<dyn AudioCheckSession>, AudioCheckError>;
}

pub trait AudioCheckSession {
    /// Feed the test tone and return the RMS level of available microphone data.
    fn poll_level(&mut self) -> Result<Option<f32>, AudioCheckError>;

    fn finish(&mut self, completed: bool) -> Result<(), AudioCheckError>;
}

#[derive(Debug)]
pub enum AudioCheckError {
    Unavailable,
    PermissionDenied,
    Backend(String),
}

impl std::fmt::Display for AudioCheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => f.write_str("native audio check is unavailable"),
            Self::PermissionDenied => f.write_str("microphone permission denied or revoked"),
            Self::Backend(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for AudioCheckError {}
