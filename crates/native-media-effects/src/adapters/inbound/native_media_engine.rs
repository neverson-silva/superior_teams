//! `native-media-engine` integration adapter.
//!
//! Implements [`AudioProcessor`], [`VideoProcessor`], and
//! [`AudioRenderReferenceSink`] from `superiorteams-media-core` so
//! `NativeMediaEngine` can consume `native-media-effects` without circular
//! dependencies.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use sonora_agc2::vad_wrapper::VoiceActivityDetectorWrapper;
use superiorteams_media_core::audio::AudioBlock;
use superiorteams_media_core::frame::VideoFrame;
use superiorteams_media_core::processing::{
    AudioProcessor, AudioRenderReferenceSink, ProcessorError, VideoProcessor,
};

use crate::application::pipelines::audio::AudioPipelineOrchestrator;
use crate::application::pipelines::video::VideoPipelineOrchestrator;
use crate::domain::errors::EffectsError;

const MAX_RENDER_REF_QUEUE: usize = 64;
const VAD_SAMPLE_RATE_HZ: u32 = 48_000;
const VAD_CHANNELS: u16 = 1;
const VAD_FRAME_SAMPLES: usize = (VAD_SAMPLE_RATE_HZ / 100) as usize;
const VAD_SPEECH_PROBABILITY_THRESHOLD: f32 = 0.5;

fn new_voice_activity_detector() -> VoiceActivityDetectorWrapper {
    VoiceActivityDetectorWrapper::new(sonora_simd::detect_backend(), VAD_SAMPLE_RATE_HZ as i32)
}

/// Bounded, non-blocking bridge delivering speaker playback blocks from
/// `VoicePlayback` to `AudioEffectsProcessor` for Acoustic Echo Cancellation.
pub struct AudioRenderReferenceBridge {
    queue: Mutex<VecDeque<AudioBlock>>,
}

impl AudioRenderReferenceBridge {
    pub fn new() -> Self {
        Self {
            queue: Mutex::new(VecDeque::with_capacity(MAX_RENDER_REF_QUEUE)),
        }
    }

    /// Drains queued render blocks into a reusable scratch buffer and feeds
    /// them to the audio pipeline without heap allocation in steady state.
    fn drain_into(&self, pipeline: &mut AudioPipelineOrchestrator, scratch: &mut Vec<AudioBlock>) {
        scratch.clear();
        if let Ok(mut guard) = self.queue.try_lock() {
            while let Some(block) = guard.pop_front() {
                scratch.push(block);
            }
        }
        for block in scratch.drain(..) {
            let _ = pipeline.process_render_reference(&block);
        }
    }
}

impl Default for AudioRenderReferenceBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioRenderReferenceSink for AudioRenderReferenceBridge {
    fn on_render_audio(&self, block: &AudioBlock) {
        let meta = block.metadata();
        let Ok(cloned) = AudioBlock::new_with_clock_domain(
            meta.sequence,
            meta.timestamp_ns,
            meta.clock_domain,
            meta.format,
            block.samples().to_vec(),
        ) else {
            return;
        };
        if let Ok(mut guard) = self.queue.try_lock() {
            if guard.len() >= MAX_RENDER_REF_QUEUE {
                guard.pop_front();
            }
            guard.push_back(cloned);
        }
    }
}

/// Real-time audio processor implementing `native-media-engine`'s [`AudioProcessor`].
pub struct AudioEffectsProcessor {
    orchestrator: AudioPipelineOrchestrator,
    render_bridge: Arc<AudioRenderReferenceBridge>,
    render_drain_scratch: Vec<AudioBlock>,
    voice_activity_detector: VoiceActivityDetectorWrapper,
}

impl AudioEffectsProcessor {
    pub fn new(
        orchestrator: AudioPipelineOrchestrator,
        render_bridge: Arc<AudioRenderReferenceBridge>,
    ) -> Self {
        Self {
            orchestrator,
            render_bridge,
            render_drain_scratch: Vec::with_capacity(MAX_RENDER_REF_QUEUE),
            voice_activity_detector: new_voice_activity_detector(),
        }
    }

    pub fn render_reference_sink(&self) -> Arc<dyn AudioRenderReferenceSink> {
        self.render_bridge.clone()
    }
}

impl AudioProcessor for AudioEffectsProcessor {
    fn analyze_voice_activity(
        &mut self,
        samples: &[f32],
        sample_rate_hz: u32,
        channels: u16,
    ) -> Option<bool> {
        if sample_rate_hz != VAD_SAMPLE_RATE_HZ
            || channels != VAD_CHANNELS
            || samples.len() < VAD_FRAME_SAMPLES
            || !samples.len().is_multiple_of(VAD_FRAME_SAMPLES)
        {
            return None;
        }

        let mut speech_probability = 0.0_f32;
        for frame in samples.chunks_exact(VAD_FRAME_SAMPLES) {
            speech_probability =
                speech_probability.max(self.voice_activity_detector.analyze(frame));
        }
        Some(
            speech_probability.is_finite()
                && speech_probability >= VAD_SPEECH_PROBABILITY_THRESHOLD,
        )
    }

    fn process(&mut self, block: &mut AudioBlock) -> Result<(), ProcessorError> {
        self.render_bridge
            .drain_into(&mut self.orchestrator, &mut self.render_drain_scratch);
        self.orchestrator
            .process_capture(block)
            .map_err(map_effects_error)
    }

    fn process_render_reference(&mut self, block: &AudioBlock) -> Result<(), ProcessorError> {
        self.orchestrator
            .process_render_reference(block)
            .map_err(map_effects_error)
    }

    fn reset(&mut self) {
        if let Ok(mut guard) = self.render_bridge.queue.lock() {
            guard.clear();
        }
        self.orchestrator.reset();
        self.voice_activity_detector = new_voice_activity_detector();
    }
}

/// Real-time video processor implementing `native-media-engine`'s [`VideoProcessor`].
pub struct VideoEffectsProcessor {
    orchestrator: VideoPipelineOrchestrator,
}

impl VideoEffectsProcessor {
    pub fn new(orchestrator: VideoPipelineOrchestrator) -> Self {
        Self { orchestrator }
    }

    /// Pre-warms Apple Vision / GPU shaders and buffers for instant effect toggle.
    pub fn warmup(&mut self, frame: &VideoFrame) {
        self.orchestrator.warmup(frame);
    }
}

impl VideoProcessor for VideoEffectsProcessor {
    fn process(&mut self, frame: VideoFrame) -> Result<VideoFrame, ProcessorError> {
        self.orchestrator
            .process_frame(frame)
            .map_err(map_effects_error)
    }

    fn reset(&mut self) {
        self.orchestrator.reset();
    }
}

fn map_effects_error(err: EffectsError) -> ProcessorError {
    match err {
        EffectsError::InvalidConfiguration(msg) => ProcessorError::InvalidFormat(msg),
        EffectsError::UnsupportedFormat(msg) => ProcessorError::UnsupportedFormat(msg),
        EffectsError::PipelineClosed => ProcessorError::Closed,
        other => ProcessorError::ProcessingFailed(other.to_string()),
    }
}
