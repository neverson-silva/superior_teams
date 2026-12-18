//! Generic, effect-agnostic media processing contracts.
//!
//! These traits allow external crates (such as `native-media-effects`) to
//! process audio and video streams inside `native-media-engine` without
//! introducing circular dependencies or coupling the engine to concrete effect
//! implementations.

use std::fmt;

use crate::audio::AudioBlock;
use crate::frame::VideoFrame;

/// Errors returned by an [`AudioProcessor`] or [`VideoProcessor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessorError {
    /// The input format (sample rate, channel count, pixel format, dimensions)
    /// is invalid.
    InvalidFormat(String),
    /// The processor does not support the supplied format.
    UnsupportedFormat(String),
    /// Processing failed for a frame or audio block.
    ProcessingFailed(String),
    /// The processor has not been initialized yet.
    NotInitialized,
    /// The processor has been closed or shut down.
    Closed,
}

impl fmt::Display for ProcessorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFormat(msg) => write!(f, "invalid media format: {msg}"),
            Self::UnsupportedFormat(msg) => write!(f, "unsupported media format: {msg}"),
            Self::ProcessingFailed(msg) => write!(f, "media processing failed: {msg}"),
            Self::NotInitialized => f.write_str("media processor is not initialized"),
            Self::Closed => f.write_str("media processor is closed"),
        }
    }
}

impl std::error::Error for ProcessorError {}

/// Real-time audio processor contract (e.g. AEC, noise suppression, AGC).
///
/// Implementations must avoid blocking I/O, heavy locks, and unbounded
/// allocations inside [`AudioProcessor::process`] and
/// [`AudioProcessor::process_render_reference`].
pub trait AudioProcessor: Send {
    /// Analyzes microphone-only PCM for speech activity before it is mixed or
    /// processed. The default keeps existing processors source-compatible and
    /// lets capture adapters fall back to their own level measurement.
    /// Implementations should use bounded, allocation-free work.
    fn analyze_voice_activity(
        &mut self,
        _samples: &[f32],
        _sample_rate_hz: u32,
        _channels: u16,
    ) -> Option<bool> {
        None
    }

    /// Processes a captured microphone audio block in place.
    fn process(&mut self, block: &mut AudioBlock) -> Result<(), ProcessorError>;

    /// Feeds far-end playback audio as a render reference for acoustic echo
    /// cancellation.
    fn process_render_reference(&mut self, block: &AudioBlock) -> Result<(), ProcessorError>;

    /// Resets any internal temporal state (e.g. after device change or stream
    /// discontinuity).
    fn reset(&mut self);
}

/// Real-time video processor contract (e.g. segmentation, blur, background
/// replacement, color adjustments).
pub trait VideoProcessor: Send {
    /// Processes a captured video frame and returns the resulting frame.
    fn process(&mut self, frame: VideoFrame) -> Result<VideoFrame, ProcessorError>;

    /// Returns whether processing currently leaves every frame unchanged.
    /// Encoders can use this to preserve the native frame path while effects
    /// are disabled, without converting or copying a frame just to pass it
    /// through a no-op processor.
    fn is_passthrough(&self) -> bool {
        false
    }

    /// Resets any internal temporal state (e.g. cached segmentation masks).
    fn reset(&mut self);
}

/// Non-blocking observer notified when playback audio is rendered to speakers,
/// used to supply far-end reference audio to an [`AudioProcessor`].
pub trait AudioRenderReferenceSink: Send + Sync {
    /// Delivers a rendered playback block (far-end reference).
    fn on_render_audio(&self, block: &AudioBlock);
}
