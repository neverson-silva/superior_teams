//! Composition root wiring domain policies, application orchestrators, and
//! OS-appropriate platform/DSP/GPU outbound adapters automatically by `target_os`.

use std::sync::Arc;

use crate::adapters::outbound::audio::sonora_adapter::SonoraAudioDspAdapter;
use crate::adapters::outbound::platform::detection::HostHardwareProbe;
use crate::adapters::outbound::video::cpu_segmentation::CpuHeuristicSegmenter;
use crate::adapters::outbound::video::wgpu_compositor::WgpuVideoCompositor;
use crate::application::orchestration::EffectsCoordinator;
use crate::application::ports::outbound::{
    AudioDspPort, PersonSegmentationPort, VideoCompositorPort,
};
use crate::domain::compute::CapabilityReport;

pub fn build_coordinator() -> Arc<EffectsCoordinator> {
    Arc::new(EffectsCoordinator::new(Arc::new(HostHardwareProbe)))
}

pub fn build_audio_dsp() -> Box<dyn AudioDspPort> {
    Box::new(SonoraAudioDspAdapter::new())
}

pub fn build_segmenter(_caps: &CapabilityReport) -> Box<dyn PersonSegmentationPort> {
    #[cfg(target_os = "macos")]
    {
        if let Ok(vision) = crate::adapters::outbound::platform::macos::AppleVisionSegmenter::new()
        {
            return Box::new(vision);
        }
    }
    Box::new(CpuHeuristicSegmenter)
}

pub fn build_compositor(_caps: &CapabilityReport) -> Box<dyn VideoCompositorPort> {
    Box::new(WgpuVideoCompositor::new())
}
