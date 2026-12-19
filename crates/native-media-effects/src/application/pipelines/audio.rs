//! Real-time audio pipeline orchestrator.
//!
//! Coordinates bypass, 10 ms block framing, non-finite sample sanitization,
//! render-reference delivery for AEC, and error-isolated fallback.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use superiorteams_media_core::audio::AudioBlock;

use crate::application::ports::outbound::AudioDspPort;
use crate::domain::audio::{AudioEffectsConfig, AudioMetricsSnapshot};
use crate::domain::compute::{EffectStatus, HardwareBackend};
use crate::domain::errors::EffectsError;

/// Shared control state between the control plane (`AudioEffectsHandle`) and
/// the real-time audio pipeline.
#[derive(Debug)]
pub struct SharedAudioState {
    pub config: Mutex<AudioEffectsConfig>,
    pub status: Mutex<EffectStatus>,
    pub metrics: Mutex<AudioMetricsSnapshot>,
    pub fallback_enabled: Mutex<bool>,
}

impl Default for SharedAudioState {
    fn default() -> Self {
        Self {
            config: Mutex::new(AudioEffectsConfig::default()),
            status: Mutex::new(EffectStatus::Disabled),
            metrics: Mutex::new(AudioMetricsSnapshot::default()),
            fallback_enabled: Mutex::new(true),
        }
    }
}

/// Real-time audio effects pipeline.
pub struct AudioPipelineOrchestrator {
    dsp: Box<dyn AudioDspPort>,
    shared: Arc<SharedAudioState>,
    applied_config: AudioEffectsConfig,
    degraded_status_reported: bool,
    /// Pre-allocated scratch buffer for 10 ms chunking when input blocks are
    /// not exact multiples of 10 ms.
    pending_capture: Vec<f32>,
    pending_render: Vec<f32>,
}

impl AudioPipelineOrchestrator {
    pub fn new(mut dsp: Box<dyn AudioDspPort>, shared: Arc<SharedAudioState>) -> Self {
        let config = shared.config.lock().map(|g| g.clone()).unwrap_or_default();
        let (status, degraded_status_reported) = if config.is_bypass() {
            (EffectStatus::Disabled, false)
        } else if dsp.configure(&config).is_ok() {
            active_audio_status(dsp.as_ref())
        } else {
            (
                EffectStatus::Unavailable {
                    reason: "failed to configure initial audio DSP".to_owned(),
                },
                false,
            )
        };
        if let Ok(mut guard) = shared.status.lock() {
            *guard = status;
        }
        Self {
            dsp,
            shared,
            applied_config: config,
            degraded_status_reported,
            pending_capture: Vec::with_capacity(4096),
            pending_render: Vec::with_capacity(4096),
        }
    }

    pub fn process_capture(&mut self, block: &mut AudioBlock) -> Result<(), EffectsError> {
        let start = Instant::now();
        self.sync_config_if_needed();

        if let Some(samples) = block.samples_mut() {
            sanitize_non_finite(samples);
        }

        if self.applied_config.is_bypass() {
            let rms = compute_rms(block.samples());
            if let Ok(mut m) = self.shared.metrics.lock() {
                m.blocks_processed += 1;
                m.rms_level = rms;
                m.voice_detected = false;
                m.last_process_us = start.elapsed().as_micros() as u64;
            }
            return Ok(());
        }

        let stats = match self.dsp.process_capture(block) {
            Ok(stats) => stats,
            Err(err) => {
                let fallback = self
                    .shared
                    .fallback_enabled
                    .lock()
                    .map(|g| *g)
                    .unwrap_or(true);
                if fallback {
                    if let Ok(mut status) = self.shared.status.lock() {
                        *status = EffectStatus::Fallback {
                            from: self.dsp.backend(),
                            to: HardwareBackend::Bypass,
                            reason: err.to_string(),
                        };
                    }
                    return Ok(());
                }
                return Err(err);
            }
        };
        self.update_degraded_status();

        if let Ok(mut m) = self.shared.metrics.lock() {
            m.blocks_processed += 1;
            m.rms_level = stats.rms_level;
            m.voice_detected = stats.voice_detected;
            m.echo_return_loss_enhancement_db = stats.erle_db;
            m.last_process_us = start.elapsed().as_micros() as u64;
        }
        Ok(())
    }

    pub fn process_render_reference(&mut self, block: &AudioBlock) -> Result<(), EffectsError> {
        self.sync_config_if_needed();

        if self.applied_config.is_bypass() || !self.applied_config.echo_cancellation.enabled {
            return Ok(());
        }

        let res = self.dsp.process_render(block);
        if res.is_ok()
            && let Ok(mut m) = self.shared.metrics.lock()
        {
            m.render_blocks_received += 1;
        }
        res
    }

    pub fn reset(&mut self) {
        self.pending_capture.clear();
        self.pending_render.clear();
        self.dsp.reset();
        self.degraded_status_reported = false;
    }

    fn update_degraded_status(&mut self) {
        if self.degraded_status_reported {
            return;
        }
        let Some(reason) = self.dsp.degraded_reason().map(str::to_owned) else {
            return;
        };
        if let Ok(mut status) = self.shared.status.lock() {
            *status = EffectStatus::Degraded {
                backend: self.dsp.backend(),
                reason,
            };
            self.degraded_status_reported = true;
        }
    }

    fn sync_config_if_needed(&mut self) {
        let desired = match self.shared.config.try_lock() {
            Ok(guard) => guard.clone(),
            Err(_) => return,
        };
        if desired == self.applied_config {
            return;
        }
        if desired.is_bypass() {
            self.applied_config = desired;
            self.dsp.reset();
            self.degraded_status_reported = false;
            if let Ok(mut status) = self.shared.status.lock() {
                *status = EffectStatus::Disabled;
            }
            return;
        }
        match self.dsp.configure(&desired) {
            Ok(()) => {
                self.applied_config = desired;
                let (new_status, degraded_status_reported) = active_audio_status(self.dsp.as_ref());
                self.degraded_status_reported = degraded_status_reported;
                if let Ok(mut status) = self.shared.status.lock() {
                    *status = new_status;
                }
            }
            Err(err) => {
                self.degraded_status_reported = true;
                if let Ok(mut status) = self.shared.status.lock() {
                    *status = EffectStatus::Degraded {
                        backend: self.dsp.backend(),
                        reason: err.to_string(),
                    };
                }
            }
        }
    }
}

fn active_audio_status(dsp: &dyn AudioDspPort) -> (EffectStatus, bool) {
    match dsp.degraded_reason() {
        Some(reason) => (
            EffectStatus::Degraded {
                backend: dsp.backend(),
                reason: reason.to_owned(),
            },
            true,
        ),
        None => (
            EffectStatus::Active {
                backend: dsp.backend(),
            },
            false,
        ),
    }
}

fn sanitize_non_finite(samples: &mut [f32]) {
    for s in samples {
        if !s.is_finite() {
            *s = 0.0;
        }
    }
}

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt().min(1.0)
}
