//! Outbound ports isolating audio DSP, segmentation, compositing, and hardware probing.

use superiorteams_media_core::audio::AudioBlock;
use superiorteams_media_core::frame::VideoFrame;

use crate::domain::audio::AudioEffectsConfig;
use crate::domain::compute::{CapabilityReport, HardwareBackend, QualityProfile};
use crate::domain::errors::EffectsError;
use crate::domain::video::VideoEffectsConfig;

/// Output of an [`AudioDspPort`] block processing call.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AudioDspStats {
    pub rms_level: f32,
    pub voice_detected: bool,
    pub erle_db: Option<f32>,
}

/// Outbound port for real-time audio DSP (AEC3, NS, AGC2, HPF, limiter).
pub trait AudioDspPort: Send {
    fn backend(&self) -> HardwareBackend;
    /// Reports an effect-specific fallback while keeping the DSP usable.
    fn degraded_reason(&self) -> Option<&str> {
        None
    }
    fn configure(&mut self, config: &AudioEffectsConfig) -> Result<(), EffectsError>;
    fn process_capture(&mut self, block: &mut AudioBlock) -> Result<AudioDspStats, EffectsError>;
    fn process_render(&mut self, block: &AudioBlock) -> Result<(), EffectsError>;
    fn reset(&mut self);
}

/// Grayscale `[0..=255]` person segmentation mask (`255` = foreground person, `0` = background).
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentationMask {
    pub width: u32,
    pub height: u32,
    pub timestamp_ns: u64,
    pub data: Vec<u8>,
    /// Unquantized model probabilities in `[0, 1]`, when the backend exposes
    /// them. `data` remains available for consumers that need an 8-bit mask,
    /// but spatial and temporal refinement should prefer these probabilities.
    pub probabilities: Option<Vec<f32>>,
    /// True when the model predicts opacity directly rather than person confidence.
    pub is_alpha_matte: bool,
}

impl SegmentationMask {
    pub fn validate(&self) -> Result<(), EffectsError> {
        let expected = (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or_else(|| EffectsError::InvalidConfiguration("mask dimensions overflow".into()))?;
        if self.width == 0 || self.height == 0 || self.data.len() != expected {
            return Err(EffectsError::InvalidConfiguration(
                "mask buffer length does not match width * height".into(),
            ));
        }
        if self.probabilities.as_ref().is_some_and(|values| {
            values.len() != expected
                || values
                    .iter()
                    .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        }) {
            return Err(EffectsError::InvalidConfiguration(
                "mask probability buffer is invalid".into(),
            ));
        }
        Ok(())
    }
}

/// Outbound port for person segmentation (cross-platform `tract-onnx`, Apple Vision, CPU).
pub trait PersonSegmentationPort: Send {
    fn backend(&self) -> HardwareBackend;
    fn set_quality(&mut self, _quality: QualityProfile) {}
    fn segment(&mut self, frame: &VideoFrame) -> Result<SegmentationMask, EffectsError>;
    fn reset(&mut self);
}

/// Outbound port for video background compositing, blur, and color adjustments.
pub trait VideoCompositorPort: Send {
    fn backend(&self) -> HardwareBackend;
    fn compose(
        &mut self,
        frame: VideoFrame,
        mask: Option<&SegmentationMask>,
        config: &VideoEffectsConfig,
    ) -> Result<VideoFrame, EffectsError>;
    fn reset(&mut self);
}

/// Outbound port for probing host CPU/SIMD/GPU/NPU capabilities.
pub trait HardwareProbePort: Send + Sync {
    fn probe(&self) -> CapabilityReport;
}
