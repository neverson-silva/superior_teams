use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use native_media_effects::application::pipelines::audio::{
    AudioPipelineOrchestrator, SharedAudioState,
};
use native_media_effects::application::pipelines::video::{
    SharedVideoState, VideoPipelineOrchestrator,
};
use native_media_effects::application::ports::outbound::{
    AudioDspPort, AudioDspStats, PersonSegmentationPort, SegmentationMask, VideoCompositorPort,
};
use native_media_effects::domain::audio::{AudioEffectsConfig, NoiseSuppressionLevel};
use native_media_effects::domain::compute::{EffectStatus, HardwareBackend};
use native_media_effects::domain::errors::EffectsError;
use native_media_effects::domain::video::{BackgroundMode, BlurIntensity, VideoEffectsConfig};
use superiorteams_media_core::audio::{AudioBlock, AudioFormat};
use superiorteams_media_core::clock::TimestampClockDomain;
use superiorteams_media_core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};

struct FakeAudioDsp {
    calls: Arc<AtomicUsize>,
    should_fail: bool,
}

impl AudioDspPort for FakeAudioDsp {
    fn backend(&self) -> HardwareBackend {
        HardwareBackend::CpuSimd
    }
    fn configure(&mut self, _config: &AudioEffectsConfig) -> Result<(), EffectsError> {
        Ok(())
    }
    fn process_capture(&mut self, block: &mut AudioBlock) -> Result<AudioDspStats, EffectsError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.should_fail {
            return Err(EffectsError::InferenceFailed(
                "simulated DSP failure".into(),
            ));
        }
        // Verify non-finite samples were already sanitized by orchestrator.
        assert!(block.samples().iter().all(|s| s.is_finite()));
        Ok(AudioDspStats {
            rms_level: 0.25,
            voice_detected: true,
            erle_db: None,
        })
    }
    fn process_render(&mut self, _block: &AudioBlock) -> Result<(), EffectsError> {
        Ok(())
    }
    fn reset(&mut self) {}
}

struct FakeSegmenter {
    calls: Arc<AtomicUsize>,
    should_fail: bool,
}

impl PersonSegmentationPort for FakeSegmenter {
    fn backend(&self) -> HardwareBackend {
        HardwareBackend::AppleVision
    }
    fn segment(&mut self, frame: &VideoFrame) -> Result<SegmentationMask, EffectsError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.should_fail {
            return Err(EffectsError::InferenceFailed("vision timeout".into()));
        }
        let fmt = &frame.metadata().format;
        Ok(SegmentationMask {
            is_alpha_matte: false,
            width: fmt.width,
            height: fmt.height,
            timestamp_ns: frame.metadata().timestamp_ns,
            data: vec![200; (fmt.width * fmt.height) as usize],
            probabilities: None,
        })
    }
    fn reset(&mut self) {}
}

struct FakeCompositor {
    calls: Arc<AtomicUsize>,
    last_bg: Arc<Mutex<Option<BackgroundMode>>>,
}

impl VideoCompositorPort for FakeCompositor {
    fn backend(&self) -> HardwareBackend {
        HardwareBackend::CpuSimd
    }
    fn compose(
        &mut self,
        frame: VideoFrame,
        _mask: Option<&SegmentationMask>,
        config: &VideoEffectsConfig,
    ) -> Result<VideoFrame, EffectsError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.last_bg.lock().unwrap() = Some(config.background.clone());
        Ok(frame)
    }
    fn reset(&mut self) {}
}

fn make_rgba_frame(w: u32, h: u32, ts_ns: u64) -> VideoFrame {
    let format = VideoFormat {
        pixel_format: PixelFormat::Rgba8,
        width: w,
        height: h,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: (w * 4) as usize,
            rows: h as usize,
        }],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    let meta = VideoFrameMetadata {
        sequence: ts_ns,
        timestamp_ns: ts_ns,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format,
    };
    VideoFrame::from_cpu(meta, Arc::from(vec![128u8; (w * h * 4) as usize])).unwrap()
}

#[test]
fn audio_orchestrator_skips_dsp_in_bypass_and_sanitizes_nan() {
    let calls = Arc::new(AtomicUsize::new(0));
    let shared = Arc::new(SharedAudioState::default());
    let mut orch = AudioPipelineOrchestrator::new(
        Box::new(FakeAudioDsp {
            calls: calls.clone(),
            should_fail: false,
        }),
        shared.clone(),
    );

    let fmt = AudioFormat::new(48_000, 1).unwrap();
    let mut block = AudioBlock::new(1, 0, fmt, vec![f32::NAN; 480]).unwrap();
    orch.process_capture(&mut block).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(block.samples().iter().all(|s| *s == 0.0));

    // Enable NS -> DSP is invoked.
    shared.config.lock().unwrap().noise_suppression = NoiseSuppressionLevel::High;
    let mut block2 = AudioBlock::new(2, 10_000_000, fmt, vec![f32::INFINITY; 480]).unwrap();
    orch.process_capture(&mut block2).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(matches!(
        *shared.status.lock().unwrap(),
        EffectStatus::Active {
            backend: HardwareBackend::CpuSimd
        }
    ));
}

#[test]
fn audio_orchestrator_isolates_dsp_failure_with_fallback() {
    let calls = Arc::new(AtomicUsize::new(0));
    let shared = Arc::new(SharedAudioState::default());
    shared.config.lock().unwrap().noise_suppression = NoiseSuppressionLevel::Low;
    let mut orch = AudioPipelineOrchestrator::new(
        Box::new(FakeAudioDsp {
            calls,
            should_fail: true,
        }),
        shared.clone(),
    );

    let fmt = AudioFormat::new(48_000, 1).unwrap();
    let mut block = AudioBlock::new(1, 0, fmt, vec![0.1; 480]).unwrap();
    // With fallback_enabled = true, returns Ok and records Fallback status.
    assert!(orch.process_capture(&mut block).is_ok());
    assert!(matches!(
        *shared.status.lock().unwrap(),
        EffectStatus::Fallback {
            to: HardwareBackend::Bypass,
            ..
        }
    ));

    // With fallback_enabled = false, returns Err.
    *shared.fallback_enabled.lock().unwrap() = false;
    assert!(orch.process_capture(&mut block).is_err());
}

#[test]
fn video_orchestrator_caches_mask_within_ttl_and_invalidates_on_resize() {
    let seg_calls = Arc::new(AtomicUsize::new(0));
    let comp_calls = Arc::new(AtomicUsize::new(0));
    let last_bg = Arc::new(Mutex::new(None));

    let shared = Arc::new(SharedVideoState::default());
    shared.config.lock().unwrap().background = BackgroundMode::Remove;

    let mut orch = VideoPipelineOrchestrator::new(
        Box::new(FakeSegmenter {
            calls: seg_calls.clone(),
            should_fail: false,
        }),
        Box::new(FakeCompositor {
            calls: comp_calls.clone(),
            last_bg,
        }),
        shared.clone(),
    );

    // Frame 1 at t=0 -> runs segmentation.
    orch.process_frame(make_rgba_frame(64, 48, 0)).unwrap();
    assert_eq!(seg_calls.load(Ordering::SeqCst), 1);

    // Frame 2 at t=33ms (< 100ms default TTL) -> reuses cached mask.
    orch.process_frame(make_rgba_frame(64, 48, 33_000_000))
        .unwrap();
    assert_eq!(seg_calls.load(Ordering::SeqCst), 1);
    assert_eq!(shared.metrics.lock().unwrap().mask_cache_hits, 1);

    // Frame 3 at t=200ms (> 100ms TTL) -> re-runs segmentation.
    orch.process_frame(make_rgba_frame(64, 48, 200_000_000))
        .unwrap();
    assert_eq!(seg_calls.load(Ordering::SeqCst), 2);

    // Frame 4 with different resolution at t=210ms -> invalidates cache and re-runs.
    orch.process_frame(make_rgba_frame(128, 96, 210_000_000))
        .unwrap();
    assert_eq!(seg_calls.load(Ordering::SeqCst), 3);
    assert_eq!(comp_calls.load(Ordering::SeqCst), 4);
    shared.config.lock().unwrap().background = BackgroundMode::Blur(BlurIntensity::High);
    for ts in [210_000_000, 210_000_000, 100, 101] {
        orch.process_frame(make_rgba_frame(128, 96, ts)).unwrap();
    }
    assert_eq!(seg_calls.load(Ordering::SeqCst), 7);
}

#[test]
fn video_orchestrator_fail_closed_hides_background_on_segmentation_error() {
    let seg_calls = Arc::new(AtomicUsize::new(0));
    let comp_calls = Arc::new(AtomicUsize::new(0));
    let last_bg = Arc::new(Mutex::new(None));

    let shared = Arc::new(SharedVideoState::default());
    {
        let mut cfg = shared.config.lock().unwrap();
        cfg.background = BackgroundMode::Blur(BlurIntensity::High);
        cfg.mask_policy.fail_closed = true;
    }

    let mut orch = VideoPipelineOrchestrator::new(
        Box::new(FakeSegmenter {
            calls: seg_calls,
            should_fail: true,
        }),
        Box::new(FakeCompositor {
            calls: comp_calls.clone(),
            last_bg: last_bg.clone(),
        }),
        shared.clone(),
    );

    orch.process_frame(make_rgba_frame(64, 48, 0)).unwrap();
    assert_eq!(comp_calls.load(Ordering::SeqCst), 1);
    assert!(matches!(
        *last_bg.lock().unwrap(),
        Some(BackgroundMode::SolidColor { .. })
    ));
}
