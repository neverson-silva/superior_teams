//! Real-time video pipeline orchestrator.
//!
//! Coordinates bypass, person segmentation with age/resolution-aware mask
//! caching, temporal EMA smoothing, fail-closed privacy mode, and adaptive
//! quality hysteresis.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use superiorteams_media_core::frame::{PixelFormat, VideoFrame};

use crate::application::ports::outbound::{
    PersonSegmentationPort, SegmentationMask, VideoCompositorPort,
};
use crate::domain::compute::{EffectStatus, HardwareBackend, QualityProfile};
use crate::domain::errors::EffectsError;
use crate::domain::policies::AdaptiveQualityController;
use crate::domain::video::{BackgroundMode, VideoEffectsConfig};

/// Telemetry snapshot for the video effects pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VideoMetricsSnapshot {
    pub frames_processed: u64,
    pub segmentation_runs: u64,
    pub mask_cache_hits: u64,
    pub fallback_frames: u64,
    pub last_process_us: u64,
    pub quality_level: QualityProfile,
}

/// Shared control state between the control plane (`VideoEffectsHandle`) and
/// the real-time video pipeline.
#[derive(Debug)]
pub struct SharedVideoState {
    pub config: Mutex<VideoEffectsConfig>,
    pub status: Mutex<EffectStatus>,
    pub metrics: Mutex<VideoMetricsSnapshot>,
    pub fallback_enabled: Mutex<bool>,
    pub quality_profile: Mutex<QualityProfile>,
}

impl Default for SharedVideoState {
    fn default() -> Self {
        Self {
            config: Mutex::new(VideoEffectsConfig::default()),
            status: Mutex::new(EffectStatus::Disabled),
            metrics: Mutex::new(VideoMetricsSnapshot {
                quality_level: QualityProfile::Auto,
                ..Default::default()
            }),
            fallback_enabled: Mutex::new(true),
            quality_profile: Mutex::new(QualityProfile::Auto),
        }
    }
}

/// Real-time video effects pipeline.
pub struct VideoPipelineOrchestrator {
    segmenter: Box<dyn PersonSegmentationPort>,
    compositor: Box<dyn VideoCompositorPort>,
    shared: Arc<SharedVideoState>,
    cached_mask: Option<SegmentationMask>,
    cached_frame_dims: Option<(u32, u32)>,
    previous_blur_mask: Option<(u64, u64, u32, u32, SegmentationMask)>,
    adaptive_quality: AdaptiveQualityController,
    #[cfg(debug_assertions)]
    previous: Option<(u64, u64, Instant, Instant)>,
    #[cfg(debug_assertions)]
    diagnostic_previous: Option<(u64, u64)>,
    #[cfg(debug_assertions)]
    debug_raw_mask: Option<SegmentationMask>,
    #[cfg(debug_assertions)]
    debug_stabilized_mask: Option<SegmentationMask>,
}

impl VideoPipelineOrchestrator {
    pub fn new(
        segmenter: Box<dyn PersonSegmentationPort>,
        compositor: Box<dyn VideoCompositorPort>,
        shared: Arc<SharedVideoState>,
    ) -> Self {
        // 33.33 ms budget for 30 FPS realtime video.
        let adaptive_quality = AdaptiveQualityController::new(QualityProfile::Auto, 33_333);
        Self {
            segmenter,
            compositor,
            shared,
            cached_mask: None,
            cached_frame_dims: None,
            previous_blur_mask: None,
            adaptive_quality,
            #[cfg(debug_assertions)]
            previous: None,
            #[cfg(debug_assertions)]
            diagnostic_previous: None,
            #[cfg(debug_assertions)]
            debug_raw_mask: None,
            #[cfg(debug_assertions)]
            debug_stabilized_mask: None,
        }
    }

    /// Returns the latest probability mask before and after temporal smoothing.
    /// Available only in development builds for offline diagnostic capture.
    #[cfg(debug_assertions)]
    pub fn debug_last_masks(&self) -> Option<(&SegmentationMask, &SegmentationMask)> {
        Some((
            self.debug_raw_mask.as_ref()?,
            self.debug_stabilized_mask.as_ref()?,
        ))
    }

    pub fn is_passthrough(&self) -> bool {
        self.shared
            .config
            .lock()
            .map(|config| config.is_bypass())
            .unwrap_or(true)
    }

    pub fn process_frame(&mut self, frame: VideoFrame) -> Result<VideoFrame, EffectsError> {
        let start = Instant::now();
        #[cfg(debug_assertions)]
        {
            self.debug_raw_mask = None;
            self.debug_stabilized_mask = None;
        }
        let config = self
            .shared
            .config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        #[cfg(debug_assertions)]
        let capture_diagnostics = config.requires_segmentation()
            && crate::adapters::outbound::video::diagnostics::begin_frame(
                frame.metadata().sequence,
            );
        #[cfg(debug_assertions)]
        if capture_diagnostics {
            crate::adapters::outbound::video::diagnostics::capture_frame(
                frame.metadata().sequence,
                "01-camera-effect-input",
                &frame,
            );
            crate::adapters::outbound::video::diagnostics::record_metric(
                frame.metadata().sequence,
                "segmentation_provider",
                format!("{:?}", self.segmenter.backend()),
            );
            crate::adapters::outbound::video::diagnostics::record_metric(
                frame.metadata().sequence,
                "frame_dimensions",
                format!(
                    "{}x{}",
                    frame.metadata().format.width,
                    frame.metadata().format.height
                ),
            );
            if let Some((previous_sequence, previous_timestamp)) = self.diagnostic_previous
                && frame.metadata().sequence > previous_sequence
                && frame.metadata().timestamp_ns > previous_timestamp
            {
                let gap = frame.metadata().sequence - previous_sequence - 1;
                let elapsed_ns = frame.metadata().timestamp_ns - previous_timestamp;
                crate::adapters::outbound::video::diagnostics::record_metric(
                    frame.metadata().sequence,
                    "source_fps",
                    format!(
                        "{:.2}",
                        (frame.metadata().sequence - previous_sequence) as f64 * 1e9
                            / elapsed_ns as f64
                    ),
                );
                crate::adapters::outbound::video::diagnostics::record_metric(
                    frame.metadata().sequence,
                    "frames_skipped_before_effects",
                    gap,
                );
            }
            self.diagnostic_previous =
                Some((frame.metadata().sequence, frame.metadata().timestamp_ns));
        }

        if config.is_bypass() {
            self.cached_mask = None;
            self.cached_frame_dims = None;
            self.previous_blur_mask = None;
            #[cfg(debug_assertions)]
            {
                self.debug_raw_mask = None;
                self.debug_stabilized_mask = None;
            }
            if let Ok(mut status) = self.shared.status.lock() {
                *status = EffectStatus::Disabled;
            }
            if let Ok(mut m) = self.shared.metrics.lock() {
                m.frames_processed += 1;
                m.last_process_us = start.elapsed().as_micros() as u64;
            }
            return Ok(frame);
        }

        let configured_quality = self
            .shared
            .quality_profile
            .lock()
            .map(|g| *g)
            .unwrap_or(QualityProfile::Auto);
        let active_quality = if configured_quality != QualityProfile::Auto {
            configured_quality
        } else {
            self.adaptive_quality.current_quality()
        };

        let mask = if config.requires_segmentation() {
            // Keep the square model stable across automatic quality changes.
            self.segmenter.set_quality(
                if configured_quality == QualityProfile::Auto
                    && matches!(config.background, BackgroundMode::Blur(_))
                {
                    QualityProfile::High
                } else {
                    active_quality
                },
            );
            #[cfg(debug_assertions)]
            let segment_total_started = Instant::now();
            let mask_result = self.obtain_mask(&frame, &config);
            #[cfg(debug_assertions)]
            crate::adapters::outbound::video::diagnostics::record_timing(
                frame.metadata().sequence,
                "segmentation_temporal_total",
                segment_total_started.elapsed().as_micros() as u64,
            );
            match mask_result {
                Ok(mask) => Some(mask),
                Err(err) => {
                    if config.mask_policy.fail_closed {
                        if let Ok(mut status) = self.shared.status.lock() {
                            *status = EffectStatus::Degraded {
                                backend: self.segmenter.backend(),
                                reason: format!("fail-closed privacy active: {err}"),
                            };
                        }
                        let mut closed_cfg = config.clone();
                        closed_cfg.background = BackgroundMode::SolidColor {
                            r: 18,
                            g: 18,
                            b: 22,
                        };
                        let zero_mask = SegmentationMask {
                            is_alpha_matte: false,
                            width: frame.metadata().format.width,
                            height: frame.metadata().format.height,
                            timestamp_ns: frame.metadata().timestamp_ns,
                            data: vec![
                                0;
                                (frame.metadata().format.width as usize)
                                    * (frame.metadata().format.height as usize)
                            ],
                            probabilities: None,
                        };
                        return self
                            .compositor
                            .compose(frame, Some(&zero_mask), &closed_cfg);
                    }
                    let fallback = self
                        .shared
                        .fallback_enabled
                        .lock()
                        .map(|g| *g)
                        .unwrap_or(true);
                    if fallback {
                        if let Ok(mut status) = self.shared.status.lock() {
                            *status = EffectStatus::Fallback {
                                from: self.segmenter.backend(),
                                to: HardwareBackend::Bypass,
                                reason: err.to_string(),
                            };
                        }
                        if let Ok(mut m) = self.shared.metrics.lock() {
                            m.frames_processed += 1;
                            m.fallback_frames += 1;
                        }
                        return Ok(frame);
                    }
                    return Err(err);
                }
            }
        } else {
            self.cached_mask = None;
            None
        };
        #[cfg(debug_assertions)]
        if mask.is_none() {
            self.debug_raw_mask = None;
            self.debug_stabilized_mask = None;
        }

        #[cfg(debug_assertions)]
        let inferred = Instant::now();
        #[cfg(debug_assertions)]
        let pipeline_sequence = frame.metadata().sequence;
        let result = self.compositor.compose(frame, mask.as_ref(), &config);
        let elapsed_us = start.elapsed().as_micros() as u64;
        #[cfg(debug_assertions)]
        if capture_diagnostics {
            crate::adapters::outbound::video::diagnostics::record_timing(
                pipeline_sequence,
                "pipeline_total",
                elapsed_us,
            );
            crate::adapters::outbound::video::diagnostics::record_metric(
                pipeline_sequence,
                "compositor_provider",
                format!("{:?}", self.compositor.backend()),
            );
        }

        let active_backend = if config.requires_segmentation() {
            self.segmenter.backend()
        } else {
            self.compositor.backend()
        };

        match result {
            Ok(out_frame) => {
                #[cfg(debug_assertions)]
                if capture_diagnostics {
                    crate::adapters::outbound::video::diagnostics::capture_frame(
                        out_frame.metadata().sequence,
                        "09-composited-encoder-ready",
                        &out_frame,
                    );
                }
                if let Ok(mut status) = self.shared.status.lock() {
                    *status = EffectStatus::Active {
                        backend: active_backend,
                    };
                }
                let quality = if configured_quality != QualityProfile::Auto {
                    configured_quality
                } else {
                    self.adaptive_quality
                        .observe_frame_us(elapsed_us)
                        .unwrap_or_else(|| self.adaptive_quality.current_quality())
                };
                if let Ok(mut m) = self.shared.metrics.lock() {
                    m.frames_processed += 1;
                    m.last_process_us = elapsed_us;
                    m.quality_level = quality;
                }
                #[cfg(debug_assertions)]
                if crate::blur_trace()
                    && matches!(config.background, BackgroundMode::Blur(_))
                    && let Some(mask) = mask.as_ref()
                {
                    let meta = out_frame.metadata();
                    let now = Instant::now();
                    let seq = meta.sequence;
                    let ts = meta.timestamp_ns;
                    eprintln!(
                        "blur seq={seq} size={}x{} inference={:?} mask={}x{} age_ns={} infer_us={} compositor={:?} compose_us={} effects_us={elapsed_us}",
                        meta.format.width,
                        meta.format.height,
                        self.segmenter.backend(),
                        mask.width,
                        mask.height,
                        ts.saturating_sub(mask.timestamp_ns),
                        inferred.duration_since(start).as_micros(),
                        self.compositor.backend(),
                        now.duration_since(inferred).as_micros()
                    );
                    if let Some((old, stamp, run, end)) =
                        self.previous.replace((seq, ts, inferred, now))
                        && ts > stamp
                        && seq > old
                    {
                        eprintln!(
                            "blur source_timestamp_fps={:.2} sequence_gaps={} inference_fps={:.2} composition_fps={:.2}",
                            (seq - old) as f64 * 1e9 / (ts - stamp) as f64,
                            seq - old - 1,
                            1. / inferred.duration_since(run).as_secs_f64(),
                            1. / now.duration_since(end).as_secs_f64()
                        );
                    }
                }
                Ok(out_frame)
            }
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
                            from: self.compositor.backend(),
                            to: HardwareBackend::Bypass,
                            reason: err.to_string(),
                        };
                    }
                    if let Ok(mut m) = self.shared.metrics.lock() {
                        m.frames_processed += 1;
                        m.fallback_frames += 1;
                        m.last_process_us = elapsed_us;
                    }
                    // If we reach here, we couldn't compose; return error only when fallback disabled.
                    Err(err)
                } else {
                    Err(err)
                }
            }
        }
    }

    pub(crate) fn is_bypassed(&self) -> bool {
        self.shared
            .config
            .lock()
            .map(|config| config.is_bypass())
            .unwrap_or(false)
    }

    pub fn reset(&mut self) {
        self.cached_mask = None;
        self.cached_frame_dims = None;
        self.previous_blur_mask = None;
        #[cfg(debug_assertions)]
        {
            self.previous = None;
            self.diagnostic_previous = None;
            self.debug_raw_mask = None;
            self.debug_stabilized_mask = None;
        }
        self.segmenter.reset();
        self.compositor.reset();
    }

    /// Pre-warms the neural segmentation engine and GPU compositor buffers for
    /// the supplied frame geometry so toggling blur or virtual backgrounds
    /// applies instantaneously with zero cold-start lag.
    pub fn warmup(&mut self, frame: &VideoFrame) {
        let warmup_cfg = VideoEffectsConfig {
            background: BackgroundMode::Blur(crate::domain::video::BlurIntensity::High),
            ..Default::default()
        };
        let mask = self.segmenter.segment(frame).ok();
        let _ = self
            .compositor
            .compose(frame.clone(), mask.as_ref(), &warmup_cfg);
        if let Some(m) = mask {
            let fmt = &frame.metadata().format;
            self.cached_mask = Some(m);
            self.cached_frame_dims = Some((fmt.width, fmt.height));
        }
    }

    fn obtain_mask(
        &mut self,
        frame: &VideoFrame,
        config: &VideoEffectsConfig,
    ) -> Result<SegmentationMask, EffectsError> {
        let meta = frame.metadata();
        let width = meta.format.width;
        let height = meta.format.height;
        let max_age_ns = config.mask_policy.max_mask_age_ms.saturating_mul(1_000_000);

        // Blur never reuses a silhouette, even on repeated or regressing camera clocks.
        let blur = matches!(config.background, BackgroundMode::Blur(_));
        if !blur
            && max_age_ns > 0
            && let (Some(cached), Some((cw, ch))) = (&self.cached_mask, self.cached_frame_dims)
        {
            let age_ns = meta.timestamp_ns.saturating_sub(cached.timestamp_ns);
            if cw == width
                && ch == height
                && meta.timestamp_ns > cached.timestamp_ns
                && age_ns <= max_age_ns
            {
                #[cfg(debug_assertions)]
                {
                    self.debug_raw_mask = Some(cached.clone());
                    self.debug_stabilized_mask = Some(cached.clone());
                }
                if let Ok(mut m) = self.shared.metrics.lock() {
                    m.mask_cache_hits += 1;
                }
                return Ok(cached.clone());
            }
        }

        let mut fresh = self.segmenter.segment(frame)?;
        fresh.validate()?;

        #[cfg(debug_assertions)]
        let raw_fresh = fresh.clone();

        #[cfg(debug_assertions)]
        {
            crate::adapters::outbound::video::diagnostics::capture_mask(
                meta.sequence,
                "03-mask-probability-raw",
                &raw_fresh,
            );
            crate::adapters::outbound::video::diagnostics::record_metric(
                meta.sequence,
                "mask_dimensions",
                format!("{}x{}", raw_fresh.width, raw_fresh.height),
            );
            crate::adapters::outbound::video::diagnostics::capture_upscaled_mask(
                meta.sequence,
                "04-mask-bilinear-upscaled",
                &raw_fresh,
                width,
                height,
            );
        }

        if fresh.timestamp_ns != meta.timestamp_ns {
            return Err(EffectsError::InferenceFailed(
                "mask timestamp differs from input".into(),
            ));
        }
        let temporal_previous = if blur {
            self.previous_blur_mask.as_ref().and_then(
                |(sequence, timestamp_ns, previous_width, previous_height, previous_mask)| {
                    (meta.sequence > *sequence
                        && meta.sequence - *sequence <= 2
                        && meta.timestamp_ns > *timestamp_ns
                        && meta.timestamp_ns - *timestamp_ns <= 100_000_000
                        && width == *previous_width
                        && height == *previous_height)
                        .then_some(previous_mask)
                },
            )
        } else {
            self.cached_mask.as_ref()
        };
        if let Some(prev) = temporal_previous
            && meta.timestamp_ns > prev.timestamp_ns
            && !fresh.is_alpha_matte
            && !prev.is_alpha_matte
            && prev.width == fresh.width
            && prev.height == fresh.height
            && config.mask_policy.temporal_smoothing > 0.0
            && !crate::blur_disable_temporal_mask()
        {
            // Motion-adaptive temporal EMA: stabilizes subtle jitter on hair
            // and shoulders while reacting immediately to fast head/hand motion
            // without ghosting trails.
            let base_alpha = config.mask_policy.temporal_smoothing.clamp(0.0, 0.9);
            if let (Some(current), Some(previous)) =
                (fresh.probabilities.as_mut(), prev.probabilities.as_ref())
            {
                for (cur, old) in current.iter_mut().zip(previous) {
                    *cur = temporal_blend_probability(*cur, *old, base_alpha);
                }
                for (data, probability) in fresh.data.iter_mut().zip(current.iter()) {
                    *data = (probability * 255.0).round() as u8;
                }
            } else {
                for (cur, old) in fresh.data.iter_mut().zip(prev.data.iter()) {
                    let c = f32::from(*cur) / 255.0;
                    let o = f32::from(*old) / 255.0;
                    *cur = (temporal_blend_probability(c, o, base_alpha) * 255.0).round() as u8;
                }
            }
        }

        if let Ok(mut m) = self.shared.metrics.lock() {
            m.segmentation_runs += 1;
        }
        self.cached_mask = (!blur && !fresh.is_alpha_matte).then(|| fresh.clone());
        self.cached_frame_dims = Some((width, height));
        self.previous_blur_mask = (blur && !fresh.is_alpha_matte).then(|| {
            (
                meta.sequence,
                meta.timestamp_ns,
                width,
                height,
                fresh.clone(),
            )
        });
        #[cfg(debug_assertions)]
        {
            crate::adapters::outbound::video::diagnostics::capture_mask(
                meta.sequence,
                "06-mask-temporal-stabilized",
                &fresh,
            );
            self.debug_raw_mask = Some(raw_fresh);
            self.debug_stabilized_mask = Some(fresh.clone());
        }
        Ok(fresh)
    }
}

fn temporal_blend_probability(current: f32, previous: f32, base_alpha: f32) -> f32 {
    let diff = (current - previous).abs();
    // Smoothly drop temporal weight when per-pixel motion exceeds 8%..32%.
    let t = ((diff - 0.08) / 0.24).clamp(0.0, 1.0);
    let motion_factor = 1.0 - (t * t * (3.0 - 2.0 * t));
    let alpha = base_alpha * motion_factor;
    current * (1.0 - alpha) + previous * alpha
}

#[cfg(test)]
mod temporal_mask_tests {
    use super::temporal_blend_probability;

    #[test]
    fn temporal_blend_dampens_small_jitter_and_does_not_lag_large_motion() {
        let stabilized = temporal_blend_probability(0.51, 0.49, 0.25);
        assert!((stabilized - 0.505).abs() < 0.001);
        assert_eq!(temporal_blend_probability(1.0, 0.0, 0.25), 1.0);
        assert_eq!(temporal_blend_probability(0.0, 1.0, 0.25), 0.0);
    }
}

/// Validates that a CPU `VideoFrame` has a supported format and non-empty plane data.
pub fn validate_cpu_video_frame(frame: &VideoFrame) -> Result<(), EffectsError> {
    let fmt = &frame.metadata().format;
    match fmt.pixel_format {
        PixelFormat::Rgba8
        | PixelFormat::Bgra8
        | PixelFormat::Nv12
        | PixelFormat::Yuyv
        | PixelFormat::Gray8 => {}
        other => {
            return Err(EffectsError::UnsupportedFormat(format!(
                "pixel format {other:?} is not supported by CPU compositor"
            )));
        }
    }
    if frame.cpu_bytes().is_none() {
        return Err(EffectsError::UnsupportedFormat(
            "native GPU surface requires native/GPU adapter or CPU readback".to_owned(),
        ));
    }
    Ok(())
}
