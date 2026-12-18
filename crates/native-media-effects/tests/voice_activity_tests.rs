use native_media_effects::NativeMediaEffects;
use superiorteams_media_core::processing::AudioProcessor;

#[test]
fn voice_activity_detector_accepts_only_mono_48khz_ten_ms_frames() {
    let effects = NativeMediaEffects::new().expect("media effects initialize");
    let mut processor = effects
        .create_audio_pipeline()
        .expect("audio processor initializes");
    let silence = vec![0.0; 960];

    assert_eq!(
        processor.analyze_voice_activity(&silence, 48_000, 1),
        Some(false)
    );
    assert_eq!(processor.analyze_voice_activity(&silence, 44_100, 1), None);
    assert_eq!(processor.analyze_voice_activity(&silence, 48_000, 2), None);
    assert_eq!(
        processor.analyze_voice_activity(&silence[..400], 48_000, 1),
        None
    );
}
