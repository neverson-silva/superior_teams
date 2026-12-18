//! Encoded speech and playout at the boundary of the standalone media engine.

use std::sync::{Arc, mpsc::Receiver};

use superiorteams_media_core::processing::{AudioProcessor, AudioRenderReferenceSink};

pub const OPUS_CLOCK_HZ: u32 = 48_000;
pub const OPUS_CALL_FRAME_SAMPLES: u32 = OPUS_CLOCK_HZ / 50;
pub const MAX_OPUS_CALL_BYTES: usize = 1200;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NoiseSuppression {
    #[default]
    Auto,
    Low,
    Off,
}

impl NoiseSuppression {
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "auto" => Some(Self::Auto),
            "low" => Some(Self::Low),
            "off" | "none" => Some(Self::Off),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct VoiceProcessingSettings {
    pub noise_suppression: NoiseSuppression,
    /// Preserves music dynamics by bypassing speech noise suppression.
    pub music_mode: bool,
}

#[derive(Debug)]
pub enum CallAudioError {
    Unavailable,
    PermissionDenied,
    Backend(String),
}

impl std::fmt::Display for CallAudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => f.write_str("voice media is unavailable on this host"),
            Self::PermissionDenied => f.write_str("microphone permission denied or revoked"),
            Self::Backend(error) => f.write_str(error),
        }
    }
}

impl std::error::Error for CallAudioError {}

#[derive(Debug, PartialEq)]
pub struct VoicePacket {
    pub payload: Vec<u8>,
    /// Monotonic capture time expressed in 48 kHz Opus ticks. Wraps at 2^32.
    pub timestamp: u32,
    /// RMS of the encoded output frame, which may include effects or mixed
    /// system audio depending on the platform adapter.
    pub rms: f32,
    /// RMS of microphone-only input before effects or system-audio mixing.
    /// `None` means the adapter cannot provide a microphone-only level.
    pub microphone_rms: Option<f32>,
    /// Voice activity measured from this capture frame, when the platform has
    /// a speech detector. `Some(false)` is confirmed non-speech; `None` means
    /// the consumer may use `microphone_rms` as a level-based fallback.
    pub voice_detected: Option<bool>,
}

pub trait VoiceCapture {
    /// Returns an owned Opus access unit if one is ready.
    fn next_opus(&mut self) -> Result<Option<VoicePacket>, CallAudioError>;

    /// Updates speech processing without reopening the native input device.
    fn set_processing(&mut self, settings: VoiceProcessingSettings) -> Result<(), CallAudioError>;

    /// Mixes system output into the encoded voice stream when the adapter
    /// supports a native synchronized input. The default is unsupported.
    fn set_system_audio_mix(&mut self, _enabled: bool) -> Result<(), CallAudioError> {
        Err(CallAudioError::Unavailable)
    }

    /// Registers an external [`AudioProcessor`] (e.g. from `native-media-effects`)
    /// to process captured microphone frames before encoding.
    fn set_audio_processor(
        &mut self,
        _processor: Option<Box<dyn AudioProcessor>>,
    ) -> Result<(), CallAudioError> {
        Err(CallAudioError::Unavailable)
    }
}

pub trait VoicePlayback {
    /// Accepts an Opus access unit. Under pressure the adapter may discard
    /// audio after decoding, keeping its codec state and latency bounded.
    fn play_opus(&mut self, input: &[u8]) -> Result<(), CallAudioError>;

    /// Registers an [`AudioRenderReferenceSink`] notified when decoded playback
    /// audio is rendered to speakers, enabling far-end AEC reference.
    fn set_render_reference_sink(
        &mut self,
        _sink: Option<Arc<dyn AudioRenderReferenceSink>>,
    ) -> Result<(), CallAudioError> {
        Err(CallAudioError::Unavailable)
    }
}

/// Holds any temporary platform route changes for one call and exposes the
/// endpoint identifiers that capture and playback must open after preparation.
/// The owner should keep this lease alive until both streams have stopped.
pub trait VoiceCallRouteLease: Send {
    fn input_id(&self) -> Option<&str>;
    fn output_id(&self) -> Option<&str>;
}

/// An outbound media port. The host handles packet transport and identity.
pub trait CallAudioPort {
    /// Resolves paired call endpoints and performs temporary platform changes
    /// such as activating a Bluetooth headset's voice profile. The returned
    /// lease must outlive both capture and playback sessions.
    fn prepare_voice_call_route(
        &self,
        _input_id: Option<&str>,
        _output_id: Option<&str>,
    ) -> Result<Option<Box<dyn VoiceCallRouteLease>>, CallAudioError> {
        Ok(None)
    }

    fn request_voice_capture_access(&self) -> Result<Receiver<bool>, CallAudioError>;
    fn open_voice_capture(
        &self,
        device_id: Option<&str>,
        processing: VoiceProcessingSettings,
    ) -> Result<Box<dyn VoiceCapture>, CallAudioError>;
    /// Opens system-output capture and returns the same bounded Opus voice
    /// packets as microphone capture. Platforms may request their native
    /// recording consent while opening this stream.
    fn open_system_voice_capture(&self) -> Result<Box<dyn VoiceCapture>, CallAudioError> {
        Err(CallAudioError::Unavailable)
    }
    fn open_voice_playback(
        &self,
        device_id: Option<&str>,
    ) -> Result<Box<dyn VoicePlayback>, CallAudioError>;
}
