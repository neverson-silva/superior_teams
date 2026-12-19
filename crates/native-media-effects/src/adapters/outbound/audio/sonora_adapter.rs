//! Audio DSP adapters backed by `sonora` (pure-Rust WebRTC APM) or bypass.

use superiorteams_media_core::audio::AudioBlock;

use crate::application::ports::outbound::{AudioDspPort, AudioDspStats};
use crate::domain::audio::AudioEffectsConfig;
use crate::domain::compute::HardwareBackend;
use crate::domain::errors::EffectsError;

/// Zero-overhead bypass audio DSP adapter (used when `sonora` feature is disabled).
pub struct BypassAudioDspAdapter;

impl AudioDspPort for BypassAudioDspAdapter {
    fn backend(&self) -> HardwareBackend {
        HardwareBackend::Bypass
    }

    fn configure(&mut self, _config: &AudioEffectsConfig) -> Result<(), EffectsError> {
        Ok(())
    }

    fn process_capture(&mut self, block: &mut AudioBlock) -> Result<AudioDspStats, EffectsError> {
        let rms = compute_rms(block.samples());
        Ok(AudioDspStats {
            rms_level: rms,
            voice_detected: false,
            erle_db: None,
        })
    }

    fn process_render(&mut self, _block: &AudioBlock) -> Result<(), EffectsError> {
        Ok(())
    }

    fn reset(&mut self) {}
}

mod sonora_impl {
    use sonora::config::{
        AdaptiveDigital, EchoCanceller, FixedDigital, GainController2, HighPassFilter,
        MaxProcessingRate, NoiseSuppression, NoiseSuppressionLevel as SonoraNsLevel, Pipeline,
    };
    use sonora::{AudioProcessing, Config, StreamConfig};

    use super::super::deep_filter::{
        DEEP_FILTER_FRAME_BUDGET, DEEP_FILTER_SAMPLE_RATE, DeepFilterSuppressor,
    };
    use super::*;
    use crate::domain::audio::NoiseSuppressionLevel;

    /// Real-time audio DSP adapter powered by `sonora` (WebRTC APM in pure Rust):
    /// AEC3, AGC2, High-Pass Filter, and optional Noise Gate. DeepFilterNet3
    /// handles neural suppression for 48 kHz mono capture; Sonora's NS is the
    /// fallback for other formats or unavailable inference.
    pub struct SonoraAudioDspAdapter {
        apm: Option<AudioProcessing>,
        capture_rate_hz: u32,
        capture_channels: u16,
        render_rate_hz: u32,
        render_channels: u16,
        config: AudioEffectsConfig,
        deep_filter: Option<DeepFilterSuppressor>,
        deep_filter_attempted: bool,
        deep_filter_fallback_reason: Option<String>,
        neural_active: bool,
        /// Pre-allocated per-channel deinterleaved scratch buffers (10 ms).
        cap_in: Vec<Vec<f32>>,
        cap_out: Vec<Vec<f32>>,
        ren_in: Vec<Vec<f32>>,
        ren_out: Vec<Vec<f32>>,
        /// Residual staging when caller block size is not a multiple of 10 ms.
        cap_stage: Vec<f32>,
        ren_stage: Vec<f32>,
    }

    impl SonoraAudioDspAdapter {
        pub fn new() -> Self {
            Self {
                apm: None,
                capture_rate_hz: 48_000,
                capture_channels: 1,
                render_rate_hz: 48_000,
                render_channels: 2,
                config: AudioEffectsConfig::default(),
                deep_filter: None,
                deep_filter_attempted: false,
                deep_filter_fallback_reason: None,
                neural_active: false,
                cap_in: Vec::new(),
                cap_out: Vec::new(),
                ren_in: Vec::new(),
                ren_out: Vec::new(),
                cap_stage: Vec::with_capacity(4096),
                ren_stage: Vec::with_capacity(4096),
            }
        }

        fn ensure_apm(&mut self, cap_rate: u32, cap_ch: u16, ren_rate: u32, ren_ch: u16) {
            let needs_rebuild = self.apm.is_none()
                || self.capture_rate_hz != cap_rate
                || self.capture_channels != cap_ch
                || self.render_rate_hz != ren_rate
                || self.render_channels != ren_ch;
            if !needs_rebuild {
                return;
            }
            self.capture_rate_hz = cap_rate;
            self.capture_channels = cap_ch;
            self.render_rate_hz = ren_rate;
            self.render_channels = ren_ch;

            let use_neural = self.should_use_neural_suppression(cap_rate, cap_ch);
            let sonora_cfg = build_sonora_config(&self.config, use_neural);
            let apm = AudioProcessing::builder()
                .config(sonora_cfg)
                .capture_config(StreamConfig::new(cap_rate, cap_ch))
                .render_config(StreamConfig::new(ren_rate, ren_ch))
                .echo_detector(self.config.echo_cancellation.enabled)
                .build();
            self.apm = Some(apm);
            self.allocate_scratch(cap_rate, cap_ch, ren_rate, ren_ch);
        }

        fn allocate_scratch(&mut self, cap_rate: u32, cap_ch: u16, ren_rate: u32, ren_ch: u16) {
            let cap_frames_10ms = (cap_rate / 100).max(1) as usize;
            let ren_frames_10ms = (ren_rate / 100).max(1) as usize;
            self.cap_in = vec![vec![0.0; cap_frames_10ms]; cap_ch as usize];
            self.cap_out = vec![vec![0.0; cap_frames_10ms]; cap_ch as usize];
            self.ren_in = vec![vec![0.0; ren_frames_10ms]; ren_ch as usize];
            self.ren_out = vec![vec![0.0; ren_frames_10ms]; ren_ch as usize];
        }

        fn ensure_deep_filter(&mut self) {
            if self.deep_filter_attempted
                || self.config.noise_suppression == NoiseSuppressionLevel::Off
                || self.config.music_mode
            {
                return;
            }
            self.deep_filter_attempted = true;
            match DeepFilterSuppressor::new(self.config.noise_suppression) {
                Ok(model) => {
                    self.deep_filter = Some(model);
                    self.deep_filter_fallback_reason = None;
                }
                Err(error) => {
                    self.deep_filter = None;
                    self.deep_filter_fallback_reason = Some(format!(
                        "DeepFilterNet3 initialization failed; using Sonora noise suppression: {error}"
                    ));
                    tracing::warn!(
                        error = %error,
                        "DeepFilterNet3 is unavailable; using Sonora noise suppression"
                    );
                }
            }
        }

        fn should_use_neural_suppression(&self, rate: u32, channels: u16) -> bool {
            self.config.noise_suppression != NoiseSuppressionLevel::Off
                && !self.config.music_mode
                && rate == DEEP_FILTER_SAMPLE_RATE
                && channels == 1
                && self
                    .deep_filter
                    .as_ref()
                    .is_some_and(DeepFilterSuppressor::is_available)
        }

        fn sync_neural_mode(&mut self, should_run: bool) {
            if self.neural_active && !should_run {
                let reset_failed = self
                    .deep_filter
                    .as_mut()
                    .is_some_and(|model| model.reset().is_err());
                if reset_failed {
                    self.deep_filter = None;
                    self.deep_filter_attempted = false;
                    self.deep_filter_fallback_reason = Some(
                        "DeepFilterNet3 could not reset its stream state; using Sonora noise suppression"
                            .to_owned(),
                    );
                }
            }
            let neural_active = should_run
                && self
                    .deep_filter
                    .as_ref()
                    .is_some_and(DeepFilterSuppressor::is_available);
            let suppression_requested = self.config.noise_suppression != NoiseSuppressionLevel::Off
                && !self.config.music_mode;
            if !suppression_requested || neural_active {
                self.deep_filter_fallback_reason = None;
            } else if self.deep_filter_fallback_reason.is_none()
                && self
                    .deep_filter
                    .as_ref()
                    .is_some_and(DeepFilterSuppressor::is_available)
            {
                self.deep_filter_fallback_reason = Some(
                    "DeepFilterNet3 requires mono 48 kHz capture; using Sonora noise suppression"
                        .to_owned(),
                );
            }
            self.neural_active = neural_active;
        }

        fn process_capture_chunk(
            apm: &mut Option<AudioProcessing>,
            config: &AudioEffectsConfig,
            neural_active: &mut bool,
            deep_filter: &mut Option<DeepFilterSuppressor>,
            fallback_reason: &mut Option<String>,
            cap_in: &mut Vec<Vec<f32>>,
            cap_out: &mut Vec<Vec<f32>>,
            samples: &mut [f32],
            frames: usize,
            channels: usize,
        ) -> Result<(), EffectsError> {
            process_10ms_capture_chunk(
                apm.as_mut().expect("apm initialized"),
                config,
                samples,
                frames,
                channels,
                cap_in,
                cap_out,
            )?;

            if !*neural_active {
                return Ok(());
            }

            let result = deep_filter
                .as_mut()
                .ok_or_else(|| {
                    EffectsError::ModelUnavailable(
                        "DeepFilterNet3 stream is not initialized".to_owned(),
                    )
                })?
                .process(samples);

            let exceeded_budget = match result {
                Ok(exceeded_budget) => exceeded_budget,
                Err(error) => {
                    let reason = format!(
                        "DeepFilterNet3 processing failed; using Sonora noise suppression: {error}"
                    );
                    *fallback_reason = Some(reason.clone());
                    *neural_active = false;
                    apm.as_mut()
                        .expect("apm initialized")
                        .apply_config(build_sonora_config(config, false));
                    tracing::warn!(reason, "switching call audio to Sonora noise suppression");
                    return Ok(());
                }
            };

            if exceeded_budget {
                let reason = format!(
                    "DeepFilterNet3 exceeded the {DEEP_FILTER_FRAME_BUDGET:?} frame budget; using Sonora noise suppression"
                );
                *fallback_reason = Some(reason.clone());
                *neural_active = false;
                apm.as_mut()
                    .expect("apm initialized")
                    .apply_config(build_sonora_config(config, false));
                tracing::warn!(reason, "switching call audio to Sonora noise suppression");
            }

            Ok(())
        }
    }

    impl Default for SonoraAudioDspAdapter {
        fn default() -> Self {
            Self::new()
        }
    }

    impl AudioDspPort for SonoraAudioDspAdapter {
        fn backend(&self) -> HardwareBackend {
            if cfg!(any(target_arch = "aarch64", target_arch = "x86_64")) {
                HardwareBackend::CpuSimd
            } else {
                HardwareBackend::CpuScalar
            }
        }

        fn degraded_reason(&self) -> Option<&str> {
            self.deep_filter_fallback_reason.as_deref()
        }

        fn configure(&mut self, config: &AudioEffectsConfig) -> Result<(), EffectsError> {
            config.validate()?;
            self.config = config.clone();
            if self.config.noise_suppression == NoiseSuppressionLevel::Off || self.config.music_mode
            {
                self.deep_filter_fallback_reason = None;
            }
            self.ensure_deep_filter();
            if let Some(model) = self.deep_filter.as_mut()
                && let Some(level) = (self.config.noise_suppression != NoiseSuppressionLevel::Off
                    && !self.config.music_mode)
                    .then_some(self.config.noise_suppression)
            {
                model.set_level(level);
            }

            let neural_active =
                self.should_use_neural_suppression(self.capture_rate_hz, self.capture_channels);
            self.sync_neural_mode(neural_active);
            if let Some(apm) = self.apm.as_mut() {
                apm.apply_config(build_sonora_config(&self.config, neural_active));
                if self.config.echo_cancellation.enabled {
                    let _ = apm.set_stream_delay_ms(i32::from(
                        self.config.echo_cancellation.stream_delay_ms,
                    ));
                }
            }
            Ok(())
        }

        fn process_capture(
            &mut self,
            block: &mut AudioBlock,
        ) -> Result<AudioDspStats, EffectsError> {
            let fmt = block.metadata().format;
            let rate = fmt.sample_rate_hz();
            let ch = fmt.channels();
            if !(8_000..=384_000).contains(&rate) || ch == 0 {
                return Err(EffectsError::UnsupportedFormat(format!(
                    "unsupported capture audio format: {rate}Hz {ch}ch"
                )));
            }

            self.ensure_apm(rate, ch, self.render_rate_hz, self.render_channels);
            let use_neural = self.should_use_neural_suppression(rate, ch);
            self.sync_neural_mode(use_neural);
            let frames_10ms = (rate / 100) as usize;
            let chunk_samples = frames_10ms * usize::from(ch);

            let samples = block.samples_mut().ok_or_else(|| {
                EffectsError::UnsupportedFormat(
                    "audio block storage is read-only native memory".to_owned(),
                )
            })?;
            let total_samples = samples.len();

            if total_samples.is_multiple_of(chunk_samples) && self.cap_stage.is_empty() {
                // Fast path: exact 10 ms multiples, zero staging overhead.
                for chunk in samples.chunks_exact_mut(chunk_samples) {
                    Self::process_capture_chunk(
                        &mut self.apm,
                        &self.config,
                        &mut self.neural_active,
                        &mut self.deep_filter,
                        &mut self.deep_filter_fallback_reason,
                        &mut self.cap_in,
                        &mut self.cap_out,
                        chunk,
                        frames_10ms,
                        usize::from(ch),
                    )?;
                }
            } else {
                // Arbitrary block size path: stage samples and emit exact 10 ms slices.
                self.cap_stage.extend_from_slice(samples);
                let mut written = 0usize;
                while self.cap_stage.len() - written >= chunk_samples
                    && written + chunk_samples <= total_samples
                {
                    let slice = &mut self.cap_stage[written..written + chunk_samples];
                    Self::process_capture_chunk(
                        &mut self.apm,
                        &self.config,
                        &mut self.neural_active,
                        &mut self.deep_filter,
                        &mut self.deep_filter_fallback_reason,
                        &mut self.cap_in,
                        &mut self.cap_out,
                        slice,
                        frames_10ms,
                        usize::from(ch),
                    )?;
                    samples[written..written + chunk_samples].copy_from_slice(slice);
                    written += chunk_samples;
                }
                if written > 0 {
                    self.cap_stage.drain(..written);
                }
                if written < total_samples {
                    // Preserve tail without distorting if less than 10 ms accumulated so far.
                    let remaining = total_samples - written;
                    if self.cap_stage.len() >= remaining {
                        let start = self.cap_stage.len() - remaining;
                        samples[written..].copy_from_slice(&self.cap_stage[start..]);
                    }
                }
            }

            if self.config.noise_gate.enabled
                && let Some(samples) = block.samples_mut()
            {
                apply_noise_gate(samples, self.config.noise_gate.threshold_dbfs);
            }

            let rms = compute_rms(block.samples());
            let voice_detected = rms > 0.008;
            let erle_db = self
                .apm
                .as_ref()
                .and_then(|a| a.statistics().echo_return_loss_enhancement)
                .map(|v| v as f32);

            Ok(AudioDspStats {
                rms_level: rms,
                voice_detected,
                erle_db,
            })
        }

        fn process_render(&mut self, block: &AudioBlock) -> Result<(), EffectsError> {
            let fmt = block.metadata().format;
            let rate = fmt.sample_rate_hz();
            let ch = fmt.channels();
            if !(8_000..=384_000).contains(&rate) || ch == 0 {
                return Err(EffectsError::UnsupportedFormat(format!(
                    "unsupported render audio format: {rate}Hz {ch}ch"
                )));
            }

            self.ensure_apm(self.capture_rate_hz, self.capture_channels, rate, ch);
            let frames_10ms = (rate / 100) as usize;
            let chunk_samples = frames_10ms * usize::from(ch);
            let apm = self.apm.as_mut().expect("apm initialized");

            if block.samples().len().is_multiple_of(chunk_samples) && self.ren_stage.is_empty() {
                for chunk in block.samples().chunks_exact(chunk_samples) {
                    process_10ms_render_chunk(
                        apm,
                        chunk,
                        frames_10ms,
                        usize::from(ch),
                        &mut self.ren_in,
                        &mut self.ren_out,
                    )?;
                }
            } else {
                self.ren_stage.extend_from_slice(block.samples());
                while self.ren_stage.len() >= chunk_samples {
                    process_10ms_render_chunk(
                        apm,
                        &self.ren_stage[..chunk_samples],
                        frames_10ms,
                        usize::from(ch),
                        &mut self.ren_in,
                        &mut self.ren_out,
                    )?;
                    self.ren_stage.drain(..chunk_samples);
                }
            }
            Ok(())
        }

        fn reset(&mut self) {
            self.cap_stage.clear();
            self.ren_stage.clear();
            self.apm = None;
            self.neural_active = false;
            self.deep_filter_fallback_reason = None;
            let reset_failed = self
                .deep_filter
                .as_mut()
                .is_some_and(|model| model.reset().is_err());
            if reset_failed {
                self.deep_filter = None;
                self.deep_filter_attempted = false;
                self.deep_filter_fallback_reason = Some(
                    "DeepFilterNet3 could not reset its stream state; using Sonora noise suppression"
                        .to_owned(),
                );
            }
        }
    }

    fn build_sonora_config(cfg: &AudioEffectsConfig, use_neural_suppression: bool) -> Config {
        let ns = if use_neural_suppression || cfg.music_mode {
            None
        } else {
            match cfg.noise_suppression {
                NoiseSuppressionLevel::Off => None,
                NoiseSuppressionLevel::Low => Some(NoiseSuppression {
                    level: SonoraNsLevel::Low,
                    analyze_linear_aec_output_when_available: cfg.echo_cancellation.enabled,
                }),
                NoiseSuppressionLevel::Moderate => Some(NoiseSuppression {
                    level: SonoraNsLevel::Moderate,
                    analyze_linear_aec_output_when_available: cfg.echo_cancellation.enabled,
                }),
                NoiseSuppressionLevel::High => Some(NoiseSuppression {
                    level: SonoraNsLevel::High,
                    analyze_linear_aec_output_when_available: cfg.echo_cancellation.enabled,
                }),
                NoiseSuppressionLevel::VeryHigh => Some(NoiseSuppression {
                    level: SonoraNsLevel::VeryHigh,
                    analyze_linear_aec_output_when_available: cfg.echo_cancellation.enabled,
                }),
            }
        };

        let aec = if cfg.echo_cancellation.enabled {
            Some(EchoCanceller {
                enforce_high_pass_filtering: true,
                ..Default::default()
            })
        } else {
            None
        };

        let agc2 = if cfg.automatic_gain.enabled {
            Some(GainController2 {
                input_volume_controller: false,
                adaptive_digital: Some(AdaptiveDigital {
                    max_gain_db: cfg.automatic_gain.max_gain_db,
                    headroom_db: (-cfg.automatic_gain.target_level_dbfs).max(1.0),
                    ..Default::default()
                }),
                fixed_digital: FixedDigital::default(),
            })
        } else if cfg.limiter {
            Some(GainController2 {
                input_volume_controller: false,
                adaptive_digital: None,
                fixed_digital: FixedDigital { gain_db: 0.0 },
            })
        } else {
            None
        };

        let hpf = if cfg.high_pass_filter || cfg.echo_cancellation.enabled {
            Some(HighPassFilter::default())
        } else {
            None
        };

        Config {
            pipeline: Pipeline {
                maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz,
                ..Default::default()
            },
            high_pass_filter: hpf,
            echo_canceller: aec,
            noise_suppression: ns,
            gain_controller2: agc2,
            ..Default::default()
        }
    }

    fn process_10ms_capture_chunk(
        apm: &mut AudioProcessing,
        cfg: &AudioEffectsConfig,
        interleaved: &mut [f32],
        frames: usize,
        channels: usize,
        scratch_in: &mut [Vec<f32>],
        scratch_out: &mut [Vec<f32>],
    ) -> Result<(), EffectsError> {
        if cfg.echo_cancellation.enabled {
            let _ = apm.set_stream_delay_ms(i32::from(cfg.echo_cancellation.stream_delay_ms));
        }
        deinterleave(interleaved, frames, channels, scratch_in);
        let res = match channels {
            1 => {
                let in_refs = [&scratch_in[0][..frames]];
                let mut out_refs = [&mut scratch_out[0][..frames]];
                apm.process_capture_f32(&in_refs, &mut out_refs)
            }
            2 => {
                let (out0, out1) = scratch_out.split_at_mut(1);
                let in_refs = [&scratch_in[0][..frames], &scratch_in[1][..frames]];
                let mut out_refs = [&mut out0[0][..frames], &mut out1[0][..frames]];
                apm.process_capture_f32(&in_refs, &mut out_refs)
            }
            _ => {
                let in_refs: Vec<&[f32]> = scratch_in.iter().map(|v| &v[..frames]).collect();
                let mut out_refs: Vec<&mut [f32]> =
                    scratch_out.iter_mut().map(|v| &mut v[..frames]).collect();
                apm.process_capture_f32(&in_refs, &mut out_refs)
            }
        };
        res.map_err(|e| EffectsError::BackendInitializationFailed(e.to_string()))?;
        interleave(scratch_out, frames, channels, interleaved);
        Ok(())
    }

    fn process_10ms_render_chunk(
        apm: &mut AudioProcessing,
        interleaved: &[f32],
        frames: usize,
        channels: usize,
        scratch_in: &mut [Vec<f32>],
        scratch_out: &mut [Vec<f32>],
    ) -> Result<(), EffectsError> {
        deinterleave(interleaved, frames, channels, scratch_in);
        let res = match channels {
            1 => {
                let in_refs = [&scratch_in[0][..frames]];
                let mut out_refs = [&mut scratch_out[0][..frames]];
                apm.process_render_f32(&in_refs, &mut out_refs)
            }
            2 => {
                let (out0, out1) = scratch_out.split_at_mut(1);
                let in_refs = [&scratch_in[0][..frames], &scratch_in[1][..frames]];
                let mut out_refs = [&mut out0[0][..frames], &mut out1[0][..frames]];
                apm.process_render_f32(&in_refs, &mut out_refs)
            }
            _ => {
                let in_refs: Vec<&[f32]> = scratch_in.iter().map(|v| &v[..frames]).collect();
                let mut out_refs: Vec<&mut [f32]> =
                    scratch_out.iter_mut().map(|v| &mut v[..frames]).collect();
                apm.process_render_f32(&in_refs, &mut out_refs)
            }
        };
        res.map_err(|e| EffectsError::BackendInitializationFailed(e.to_string()))?;
        Ok(())
    }

    fn deinterleave(interleaved: &[f32], frames: usize, channels: usize, out: &mut [Vec<f32>]) {
        for (ch_idx, ch_buf) in out.iter_mut().enumerate().take(channels) {
            for frame_idx in 0..frames {
                ch_buf[frame_idx] = interleaved[frame_idx * channels + ch_idx];
            }
        }
    }

    fn interleave(planar: &[Vec<f32>], frames: usize, channels: usize, out: &mut [f32]) {
        for frame_idx in 0..frames {
            for (ch_idx, ch_buf) in planar.iter().enumerate().take(channels) {
                out[frame_idx * channels + ch_idx] = ch_buf[frame_idx];
            }
        }
    }

    fn apply_noise_gate(samples: &mut [f32], threshold_dbfs: f32) {
        let rms = compute_rms(samples);
        let threshold_linear = 10.0_f32.powf(threshold_dbfs / 20.0);
        if rms < threshold_linear {
            for s in samples {
                *s *= 0.05;
            }
        }
    }
}

pub use sonora_impl::SonoraAudioDspAdapter;

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt().min(1.0)
}
