use native_media_effects::{
    ComputeControlPort, ComputePreference, NativeMediaEffects, PowerProfile, QualityProfile,
};

#[test]
fn compute_probe_reports_host_os_arch_and_backends() {
    let effects = NativeMediaEffects::builder()
        .compute_preference(ComputePreference::Adaptive)
        .power_profile(PowerProfile::Balanced)
        .quality(QualityProfile::Auto)
        .fallback_enabled(true)
        .build()
        .unwrap();

    let caps = effects.compute().capabilities();
    assert!(!caps.arch.is_empty());
    assert!(!caps.detected_backends.is_empty());
    assert!(!caps.eligible_backends.is_empty());

    effects
        .compute()
        .set_preference(ComputePreference::PreferCpu)
        .unwrap();
    effects
        .compute()
        .set_power_profile(PowerProfile::HighPerformance)
        .unwrap();
    effects
        .compute()
        .set_quality_profile(QualityProfile::High)
        .unwrap();

    let snap = effects.compute().metrics();
    assert_eq!(snap.compute_preference, ComputePreference::PreferCpu);
    assert_eq!(snap.power_profile, PowerProfile::HighPerformance);
}
