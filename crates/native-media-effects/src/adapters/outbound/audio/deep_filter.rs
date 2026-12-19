//! DeepFilterNet3 neural noise suppression for mono 48 kHz call audio.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use deep_filter_rt::tract::{DfParams, DfTract, RuntimeParams};
use ndarray::{ArrayView2, ArrayViewMut2};

use crate::domain::audio::NoiseSuppressionLevel;
use crate::domain::errors::EffectsError;

pub(super) const DEEP_FILTER_SAMPLE_RATE: u32 = 48_000;
pub(super) const DEEP_FILTER_FRAME_BUDGET: Duration = Duration::from_millis(10);

const FRAME_SAMPLES: usize = 480;
const CONSECUTIVE_SLOW_FRAME_LIMIT: u8 = 5;

static MODEL_TEMPLATE: OnceLock<Mutex<Option<DfTract>>> = OnceLock::new();

/// Owns independent temporal state and scratch buffers for one call pipeline.
pub(super) struct DeepFilterSuppressor {
    model: DfTract,
    level: NoiseSuppressionLevel,
    input: Vec<f32>,
    output: Vec<f32>,
    consecutive_slow_frames: u8,
    disabled_for_budget: bool,
}

impl DeepFilterSuppressor {
    pub(super) fn new(level: NoiseSuppressionLevel) -> Result<Self, EffectsError> {
        let mut model = model_template()?;
        set_attenuation(&mut model, level);
        Ok(Self {
            model,
            level,
            input: vec![0.0; FRAME_SAMPLES],
            output: vec![0.0; FRAME_SAMPLES],
            consecutive_slow_frames: 0,
            disabled_for_budget: false,
        })
    }

    pub(super) fn is_available(&self) -> bool {
        !self.disabled_for_budget
    }

    pub(super) fn set_level(&mut self, level: NoiseSuppressionLevel) {
        self.level = level;
        set_attenuation(&mut self.model, level);
        self.consecutive_slow_frames = 0;
        self.disabled_for_budget = false;
    }

    pub(super) fn reset(&mut self) -> Result<(), EffectsError> {
        self.model = model_template()?;
        set_attenuation(&mut self.model, self.level);
        self.input.fill(0.0);
        self.output.fill(0.0);
        self.consecutive_slow_frames = 0;
        self.disabled_for_budget = false;
        Ok(())
    }

    /// Processes one 10 ms mono frame. Returns `true` when sustained inference
    /// time exceeds the frame budget and the caller should switch to Sonora NS.
    pub(super) fn process(&mut self, samples: &mut [f32]) -> Result<bool, EffectsError> {
        if samples.len() != FRAME_SAMPLES {
            return Err(EffectsError::UnsupportedFormat(format!(
                "DeepFilterNet requires {FRAME_SAMPLES} samples per frame"
            )));
        }

        self.input.copy_from_slice(samples);
        let noisy = ArrayView2::from_shape((1, FRAME_SAMPLES), &self.input)
            .map_err(|error| EffectsError::InferenceFailed(error.to_string()))?;
        let enhanced = ArrayViewMut2::from_shape((1, FRAME_SAMPLES), &mut self.output)
            .map_err(|error| EffectsError::InferenceFailed(error.to_string()))?;

        let started = Instant::now();
        self.model
            .process(noisy, enhanced)
            .map_err(|error| EffectsError::InferenceFailed(error.to_string()))?;
        samples.copy_from_slice(&self.output);

        if started.elapsed() > DEEP_FILTER_FRAME_BUDGET {
            self.consecutive_slow_frames = self.consecutive_slow_frames.saturating_add(1);
            if self.consecutive_slow_frames >= CONSECUTIVE_SLOW_FRAME_LIMIT {
                self.disabled_for_budget = true;
                return Ok(true);
            }
        } else {
            self.consecutive_slow_frames = 0;
        }

        Ok(false)
    }
}

fn model_template() -> Result<DfTract, EffectsError> {
    let template = MODEL_TEMPLATE.get_or_init(|| Mutex::new(None));
    let mut guard = template
        .lock()
        .map_err(|_| EffectsError::ModelUnavailable("DeepFilterNet model lock poisoned".into()))?;

    if guard.is_none() {
        let params = DfParams::default();
        let runtime = RuntimeParams::default_with_ch(1);
        let model = DfTract::new(params, &runtime)
            .map_err(|error| EffectsError::ModelUnavailable(error.to_string()))?;
        if model.sr != DEEP_FILTER_SAMPLE_RATE as usize
            || model.hop_size != FRAME_SAMPLES
            || model.ch != 1
        {
            return Err(EffectsError::ModelIncompatible(format!(
                "expected mono {} Hz / {} sample frames, got {} Hz / {} samples / {} channels",
                DEEP_FILTER_SAMPLE_RATE, FRAME_SAMPLES, model.sr, model.hop_size, model.ch
            )));
        }
        *guard = Some(model);
    }

    Ok(guard
        .as_ref()
        .expect("DeepFilterNet template initialized")
        .clone())
}

fn set_attenuation(model: &mut DfTract, level: NoiseSuppressionLevel) {
    let attenuation_db = match level {
        NoiseSuppressionLevel::Off => 0.0,
        NoiseSuppressionLevel::Low => 10.0,
        NoiseSuppressionLevel::Moderate => 20.0,
        NoiseSuppressionLevel::High => 30.0,
        NoiseSuppressionLevel::VeryHigh => 40.0,
    };
    model.set_atten_lim(attenuation_db);
}
