//! Bounded speech cleanup used by the CoreAudio call-capture adapter.
//!
//! DeepFilterNet is initialized away from CoreAudio's callback. The call
//! worker processes fixed 10 ms Opus frames after capture, so model work never
//! runs on a realtime system callback and the capture queue stays bounded.

use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use df::tract::{DfParams, DfTract, ReduceMask, RuntimeParams};
use ndarray::{ArrayView2, ArrayViewMut2};
use superiorteams_media_application::ports::call_audio::{
    NoiseSuppression, VoiceProcessingSettings,
};

const FRAME_SAMPLES: usize = 480;
const WARM_UP_FRAMES: usize = 100;
const MAX_FRAME_TIME: Duration = Duration::from_millis(6);
const SLOW_FRAME_LIMIT: u8 = 5;

static MODEL: Mutex<Option<DfTract>> = Mutex::new(None);
static START_MODEL: Once = Once::new();

/// Per-capture processing state. No model loading or allocation occurs in the
/// CoreAudio callback; scratch memory is allocated before capture begins.
pub(super) struct VoiceNoiseSuppressor {
    settings: VoiceProcessingSettings,
    model: Option<DfTract>,
    input: Vec<f32>,
    output: Vec<f32>,
    consecutive_slow_frames: u8,
    bypassed_for_budget: bool,
}

impl VoiceNoiseSuppressor {
    pub(super) fn new(settings: VoiceProcessingSettings) -> Self {
        if needs_model(settings) {
            prepare_model();
        }
        Self {
            settings,
            model: ready_model(),
            input: vec![0.0; FRAME_SAMPLES],
            output: vec![0.0; FRAME_SAMPLES],
            consecutive_slow_frames: 0,
            bypassed_for_budget: false,
        }
    }

    pub(super) fn set_settings(&mut self, settings: VoiceProcessingSettings) {
        if self.settings == settings {
            return;
        }
        self.settings = settings;
        self.consecutive_slow_frames = 0;
        self.bypassed_for_budget = false;
        if needs_model(settings) {
            prepare_model();
            if self.model.is_none() {
                self.model = ready_model();
            }
        }
    }

    pub(super) fn process(&mut self, samples: &mut [f32]) {
        if samples.len() != FRAME_SAMPLES || !needs_model(self.settings) || self.bypassed_for_budget
        {
            return;
        }
        if self.model.is_none() {
            self.model = ready_model();
        }
        let Some(model) = self.model.as_mut() else {
            // The background loader is still warming the model. Keep the
            // microphone live and pass through until it is available.
            return;
        };

        self.input.copy_from_slice(samples);
        let started = Instant::now();
        let (Ok(noisy), Ok(enhanced)) = (
            ArrayView2::from_shape((1, FRAME_SAMPLES), &self.input),
            ArrayViewMut2::from_shape((1, FRAME_SAMPLES), &mut self.output),
        ) else {
            return;
        };
        if model.process(noisy, enhanced).is_err() {
            return;
        }

        // `low` keeps half of the dry signal. `auto` uses the complete model
        // output; music mode bypasses the speech model entirely.
        let wet = match self.settings.noise_suppression {
            NoiseSuppression::Auto => 1.0,
            NoiseSuppression::Low => 0.5,
            NoiseSuppression::Off => 0.0,
        };
        for ((sample, dry), enhanced) in samples.iter_mut().zip(&self.input).zip(&self.output) {
            *sample = dry + (enhanced - dry) * wet;
        }

        if started.elapsed() > MAX_FRAME_TIME {
            self.consecutive_slow_frames = self.consecutive_slow_frames.saturating_add(1);
            if self.consecutive_slow_frames >= SLOW_FRAME_LIMIT {
                // Preserve real-time latency instead of allowing model work
                // to accumulate behind the microphone queue.
                self.bypassed_for_budget = true;
            }
        } else {
            self.consecutive_slow_frames = 0;
        }
    }
}

fn needs_model(settings: VoiceProcessingSettings) -> bool {
    !settings.music_mode && settings.noise_suppression != NoiseSuppression::Off
}

fn prepare_model() {
    START_MODEL.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("native-media-noise-model".into())
            .spawn(|| {
                if let Ok(mut model) = MODEL.lock() {
                    *model = load_model();
                }
            });
    });
}

fn ready_model() -> Option<DfTract> {
    MODEL.lock().ok()?.as_ref().map(DfTract::fork)
}

fn load_model() -> Option<DfTract> {
    let mut model = DfTract::new(DfParams::default(), &runtime_params()).ok()?;
    if model.hop_size != FRAME_SAMPLES {
        return None;
    }
    warm_up(&mut model);
    Some(model)
}

fn runtime_params() -> RuntimeParams {
    RuntimeParams::default_with_ch(1)
        .with_atten_lim(30.0)
        .with_thresholds(-15.0, 35.0, 35.0)
        .with_mask_reduce(ReduceMask::MAX)
}

fn warm_up(model: &mut DfTract) {
    let mut enhanced = vec![0.0; FRAME_SAMPLES];
    for frame_index in 0..WARM_UP_FRAMES {
        let pitch = 110.0 + 40.0 * (frame_index as f32 * 0.07).sin();
        let noisy = (0..FRAME_SAMPLES)
            .map(|sample_index| {
                let time = (frame_index * FRAME_SAMPLES + sample_index) as f32 / 48_000.0;
                (1..=30)
                    .map(|harmonic| {
                        let frequency = pitch * harmonic as f32;
                        let formant = [700.0_f32, 1200.0, 2600.0]
                            .iter()
                            .map(|center| (-((frequency - center) / 150.0).powi(2)).exp())
                            .sum::<f32>()
                            + 0.05;
                        formant * (std::f32::consts::TAU * frequency * time).sin()
                    })
                    .sum::<f32>()
                    * 0.03
            })
            .collect::<Vec<_>>();
        let (Ok(noisy), Ok(enhanced)) = (
            ArrayView2::from_shape((1, FRAME_SAMPLES), &noisy),
            ArrayViewMut2::from_shape((1, FRAME_SAMPLES), &mut enhanced),
        ) else {
            return;
        };
        let _ = model.process(noisy, enhanced);
    }
}
