//! Shared coordinator for hardware capabilities, compute preferences, and
//! unified audio/video metrics.

use std::sync::{Arc, Mutex};

use crate::application::pipelines::audio::SharedAudioState;
use crate::application::pipelines::video::{SharedVideoState, VideoMetricsSnapshot};
use crate::application::ports::inbound::ComputeControlPort;
use crate::application::ports::outbound::HardwareProbePort;
use crate::domain::audio::AudioMetricsSnapshot;
use crate::domain::compute::{CapabilityReport, ComputePreference, PowerProfile, QualityProfile};
use crate::domain::errors::EffectsError;

/// Unified metrics snapshot across audio, video, and compute.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectsMetricsSnapshot {
    pub audio: AudioMetricsSnapshot,
    pub video: VideoMetricsSnapshot,
    pub compute_preference: ComputePreference,
    pub power_profile: PowerProfile,
}

/// Coordinates shared compute policy, hardware probe, and audio/video state.
pub struct EffectsCoordinator {
    probe: Arc<dyn HardwareProbePort>,
    pub audio_state: Arc<SharedAudioState>,
    pub video_state: Arc<SharedVideoState>,
    preference: Mutex<ComputePreference>,
    power_profile: Mutex<PowerProfile>,
    fallback_enabled: Mutex<bool>,
}

impl EffectsCoordinator {
    pub fn new(probe: Arc<dyn HardwareProbePort>) -> Self {
        Self {
            probe,
            audio_state: Arc::new(SharedAudioState::default()),
            video_state: Arc::new(SharedVideoState::default()),
            preference: Mutex::new(ComputePreference::Adaptive),
            power_profile: Mutex::new(PowerProfile::Balanced),
            fallback_enabled: Mutex::new(true),
        }
    }

    pub fn preference(&self) -> ComputePreference {
        self.preference
            .lock()
            .map(|g| *g)
            .unwrap_or(ComputePreference::Adaptive)
    }

    pub fn quality_profile(&self) -> QualityProfile {
        self.video_state
            .quality_profile
            .lock()
            .map(|g| *g)
            .unwrap_or(QualityProfile::Auto)
    }

    pub fn fallback_enabled(&self) -> bool {
        self.fallback_enabled.lock().map(|g| *g).unwrap_or(true)
    }

    pub fn metrics_snapshot(&self) -> EffectsMetricsSnapshot {
        let audio = self
            .audio_state
            .metrics
            .lock()
            .map(|g| *g)
            .unwrap_or_default();
        let video = self
            .video_state
            .metrics
            .lock()
            .map(|g| *g)
            .unwrap_or_default();
        let compute_preference = self
            .preference
            .lock()
            .map(|g| *g)
            .unwrap_or(ComputePreference::Adaptive);
        let power_profile = self
            .power_profile
            .lock()
            .map(|g| *g)
            .unwrap_or(PowerProfile::Balanced);
        EffectsMetricsSnapshot {
            audio,
            video,
            compute_preference,
            power_profile,
        }
    }
}

impl ComputeControlPort for EffectsCoordinator {
    fn set_preference(&self, preference: ComputePreference) -> Result<(), EffectsError> {
        if let Ok(mut guard) = self.preference.lock() {
            *guard = preference;
        }
        Ok(())
    }

    fn set_fallback_enabled(&self, enabled: bool) -> Result<(), EffectsError> {
        if let Ok(mut guard) = self.fallback_enabled.lock() {
            *guard = enabled;
        }
        if let Ok(mut guard) = self.audio_state.fallback_enabled.lock() {
            *guard = enabled;
        }
        if let Ok(mut guard) = self.video_state.fallback_enabled.lock() {
            *guard = enabled;
        }
        Ok(())
    }

    fn set_power_profile(&self, profile: PowerProfile) -> Result<(), EffectsError> {
        if let Ok(mut guard) = self.power_profile.lock() {
            *guard = profile;
        }
        Ok(())
    }

    fn set_quality_profile(&self, profile: QualityProfile) -> Result<(), EffectsError> {
        if let Ok(mut guard) = self.video_state.quality_profile.lock() {
            *guard = profile;
        }
        Ok(())
    }

    fn capabilities(&self) -> CapabilityReport {
        self.probe.probe()
    }
}
