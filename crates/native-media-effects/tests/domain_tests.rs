use native_media_effects::domain::audio::{
    AudioEffectsConfig, AutomaticGainConfig, EchoCancellationConfig, NoiseGateConfig,
    NoiseSuppressionLevel,
};
use native_media_effects::domain::compute::{
    CapabilityReport, ComputePreference, HardwareBackend, QualityProfile, SimdCapabilities,
    TargetOs,
};
use native_media_effects::domain::errors::EffectsError;
use native_media_effects::domain::policies::{
    AdaptiveQualityController, WorkloadKind, select_backend_candidates,
};
use native_media_effects::domain::video::{
    BackgroundMode, BlurIntensity, ColorAdjustments, MaskPolicy, VideoEffectsConfig,
};

#[test]
fn audio_config_defaults_to_bypass_and_validates() {
    let cfg = AudioEffectsConfig::default();
    assert!(cfg.is_bypass());
    assert!(cfg.validate().is_ok());
}

#[test]
fn audio_config_rejects_invalid_ranges_and_music_mode_conflicts() {
    let cfg = AudioEffectsConfig {
        echo_cancellation: EchoCancellationConfig {
            enabled: true,
            stream_delay_ms: 501,
        },
        ..Default::default()
    };
    assert!(matches!(
        cfg.validate(),
        Err(EffectsError::InvalidConfiguration(_))
    ));

    let cfg = AudioEffectsConfig {
        automatic_gain: AutomaticGainConfig {
            enabled: true,
            target_level_dbfs: 5.0,
            max_gain_db: 20.0,
        },
        ..Default::default()
    };
    assert!(cfg.validate().is_err());

    let cfg = AudioEffectsConfig {
        noise_gate: NoiseGateConfig {
            enabled: true,
            threshold_dbfs: f32::NAN,
        },
        ..Default::default()
    };
    assert!(cfg.validate().is_err());

    let cfg = AudioEffectsConfig {
        music_mode: true,
        noise_suppression: NoiseSuppressionLevel::High,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn video_config_defaults_to_bypass_and_validates() {
    let cfg = VideoEffectsConfig::default();
    assert!(cfg.is_bypass());
    assert!(!cfg.requires_segmentation());
    assert!(cfg.validate().is_ok());
}

#[test]
fn video_config_rejects_invalid_color_and_image_buffers() {
    let cfg = VideoEffectsConfig {
        color: ColorAdjustments {
            brightness: 2.0,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(cfg.validate().is_err());

    let cfg = VideoEffectsConfig {
        soft_focus: -0.1,
        ..Default::default()
    };
    assert!(cfg.validate().is_err());

    let cfg = VideoEffectsConfig {
        mask_policy: MaskPolicy {
            temporal_smoothing: 1.5,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(cfg.validate().is_err());

    let cfg = VideoEffectsConfig {
        background: BackgroundMode::ImageRgba {
            width: 10,
            height: 10,
            rgba: std::sync::Arc::from(vec![0; 10]),
        },
        ..Default::default()
    };
    assert!(cfg.validate().is_err());
}

#[test]
fn video_config_detects_segmentation_requirement() {
    let mut cfg = VideoEffectsConfig {
        background: BackgroundMode::Blur(BlurIntensity::Low),
        ..Default::default()
    };
    assert!(!cfg.is_bypass());
    assert!(cfg.requires_segmentation());

    cfg.background = BackgroundMode::Blur(BlurIntensity::Off);
    assert!(cfg.is_bypass());
    assert!(!cfg.requires_segmentation());
}

#[test]
fn backend_selection_respects_per_workload_preferences() {
    let caps = CapabilityReport {
        os: TargetOs::MacOs,
        arch: "aarch64".to_owned(),
        simd: SimdCapabilities {
            neon: true,
            ..Default::default()
        },
        detected_backends: vec![
            HardwareBackend::AppleVision,
            HardwareBackend::AppleNeuralEngine,
            HardwareBackend::Metal,
            HardwareBackend::CpuSimd,
            HardwareBackend::CpuScalar,
        ],
        eligible_backends: vec![
            HardwareBackend::AppleVision,
            HardwareBackend::Metal,
            HardwareBackend::CpuSimd,
            HardwareBackend::CpuScalar,
        ],
        compiled_features: vec!["audio", "video", "cpu", "sonora"],
        headless: false,
    };
    // Audio DSP prefers CPU SIMD even when GPU/Vision are present.
    let audio_candidates =
        select_backend_candidates(WorkloadKind::AudioDsp, ComputePreference::Adaptive, &caps);
    assert_eq!(audio_candidates[0], HardwareBackend::CpuSimd);

    // Video AI segmentation under Adaptive prefers OS-native Vision/NPU backends
    // when available (macOS AppleVision) and falls back to cross-platform SIMD
    // neural segmentation on Windows/Linux or hosts without Vision/NPU.
    let seg_candidates = select_backend_candidates(
        WorkloadKind::VideoAiSegmentation,
        ComputePreference::Adaptive,
        &caps,
    );
    assert_eq!(seg_candidates[0], HardwareBackend::AppleVision);
    assert!(seg_candidates.contains(&HardwareBackend::CpuSimd));
    assert!(seg_candidates.contains(&HardwareBackend::AppleVision));
    assert!(seg_candidates.contains(&HardwareBackend::Metal));

    // PreferNpu prioritizes AppleVision / OS NPU backends when eligible.
    let npu_candidates = select_backend_candidates(
        WorkloadKind::VideoAiSegmentation,
        ComputePreference::PreferNpu,
        &caps,
    );
    assert_eq!(npu_candidates[0], HardwareBackend::AppleVision);

    // CpuOnly excludes GPU and Vision.
    let cpu_only = select_backend_candidates(
        WorkloadKind::VideoAiSegmentation,
        ComputePreference::CpuOnly,
        &caps,
    );
    assert_eq!(
        cpu_only,
        vec![HardwareBackend::CpuSimd, HardwareBackend::CpuScalar]
    );

    // Require(unavailable) returns empty.
    let req_cuda = select_backend_candidates(
        WorkloadKind::VideoAiSegmentation,
        ComputePreference::Require(HardwareBackend::Cuda),
        &caps,
    );
    assert!(req_cuda.is_empty());
}

#[test]
fn adaptive_quality_hysteresis_prevents_single_spike_oscillation() {
    let mut ctrl = AdaptiveQualityController::new(QualityProfile::Auto, 33_333);
    assert_eq!(ctrl.current_quality(), QualityProfile::High);

    // Single slow frame must NOT downgrade.
    assert_eq!(ctrl.observe_frame_us(50_000), None);
    assert_eq!(ctrl.current_quality(), QualityProfile::High);

    // 4 more slow frames (5 total) trigger downgrade to Medium.
    for _ in 0..3 {
        assert_eq!(ctrl.observe_frame_us(50_000), None);
    }
    assert_eq!(ctrl.observe_frame_us(50_000), Some(QualityProfile::Medium));
    assert_eq!(ctrl.current_quality(), QualityProfile::Medium);

    // 30 fast frames (< budget / 2) upgrade back to High.
    for _ in 0..29 {
        assert_eq!(ctrl.observe_frame_us(5_000), None);
    }
    assert_eq!(ctrl.observe_frame_us(5_000), Some(QualityProfile::High));
}

#[test]
fn linux_selects_npu_gpu_cpu_candidates_independently_of_composition() {
    let mut caps = CapabilityReport {
        os: TargetOs::Linux,
        arch: "x86_64".into(),
        simd: Default::default(),
        detected_backends: vec![
            HardwareBackend::OpenVinoNpu,
            HardwareBackend::Wgpu,
            HardwareBackend::CpuSimd,
        ],
        eligible_backends: vec![HardwareBackend::CpuSimd],
        compiled_features: vec!["linux-openvino-npu", "linux-gpu-onnx", "linux-vulkan"],
        headless: true,
    };
    let order = |workload, caps: &CapabilityReport| {
        select_backend_candidates(workload, ComputePreference::Adaptive, caps)
    };
    assert_eq!(
        order(WorkloadKind::VideoAiSegmentation, &caps),
        [
            HardwareBackend::OpenVinoNpu,
            HardwareBackend::Wgpu,
            HardwareBackend::CpuSimd
        ]
    );
    caps.compiled_features = vec!["linux-vulkan"];
    assert_eq!(
        order(WorkloadKind::VideoAiSegmentation, &caps),
        [HardwareBackend::CpuSimd]
    );
    assert_eq!(
        order(WorkloadKind::VideoCompositing, &caps),
        [HardwareBackend::Wgpu, HardwareBackend::CpuSimd]
    );
}
