use native_media_effects::{
    AudioControlPort, BlurIntensity, NativeMediaEffects, NoiseSuppressionLevel, VideoControlPort,
};
use superiorteams_media_engine::core::audio::{AudioBlock, AudioFormat};
use superiorteams_media_engine::core::clock::TimestampClockDomain;
use superiorteams_media_engine::core::frame::{
    Colorimetry, PixelFormat, VideoFormat, VideoFrame, VideoFrameMetadata, VideoPlaneLayout,
};
use superiorteams_media_engine::{AudioProcessor, AudioRenderReferenceSink, VideoProcessor};

#[test]
fn engine_contracts_accept_effects_pipelines_and_render_reference_bridge() {
    let effects = NativeMediaEffects::new().unwrap();
    effects.audio().set_echo_cancellation(true).unwrap();
    effects
        .audio()
        .set_noise_suppression(NoiseSuppressionLevel::Moderate)
        .unwrap();
    effects
        .video()
        .set_background_blur(BlurIntensity::Low)
        .unwrap();

    // Box as engine trait objects to verify zero-coupling contract compatibility.
    let mut audio_proc: Box<dyn AudioProcessor> =
        Box::new(effects.create_audio_pipeline().unwrap());
    let render_sink = effects.audio_render_reference_sink();
    let mut video_proc: Box<dyn VideoProcessor> =
        Box::new(effects.create_video_pipeline().unwrap());

    // Simulate VoicePlayback delivering render reference to sink.
    let ren_fmt = AudioFormat::new(48_000, 2).unwrap();
    let ren_block = AudioBlock::new(1, 0, ren_fmt, vec![0.1; 960]).unwrap();
    render_sink.on_render_audio(&ren_block);

    // Simulate VoiceCapture processing microphone block.
    let cap_fmt = AudioFormat::new(48_000, 1).unwrap();
    let mut cap_block = AudioBlock::new(1, 0, cap_fmt, vec![0.05; 480]).unwrap();
    audio_proc.process(&mut cap_block).unwrap();

    let audio_metrics = effects.audio().metrics();
    assert_eq!(audio_metrics.blocks_processed, 1);
    assert_eq!(audio_metrics.render_blocks_received, 1);

    // Simulate Video capture processing frame.
    let format = VideoFormat {
        pixel_format: PixelFormat::Rgba8,
        width: 32,
        height: 24,
        planes: vec![VideoPlaneLayout {
            offset: Some(0),
            row_stride: 32 * 4,
            rows: 24,
        }],
        colorimetry: Colorimetry::default(),
        bit_depth: 8,
    };
    let meta = VideoFrameMetadata {
        sequence: 1,
        timestamp_ns: 0,
        clock_domain: TimestampClockDomain::SystemMonotonic,
        format,
    };
    let frame = VideoFrame::from_cpu(meta, std::sync::Arc::from(vec![100u8; 32 * 24 * 4])).unwrap();
    let processed = video_proc.process(frame).unwrap();
    assert_eq!(processed.metadata().format.width, 32);
    assert_eq!(effects.video().metrics().frames_processed, 1);

    audio_proc.reset();
    video_proc.reset();
}
