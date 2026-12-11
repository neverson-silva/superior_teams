# `native-media-effects`

SDK multimídia independente, multiplataforma, hexagonal e acelerado por hardware para processamento de áudio e vídeo em tempo real no **Superior Teams**.

## Arquitetura Hexagonal

- **Domain (`src/domain/`)**: configurações, value objects, políticas de seleção de backend por efeito, histerese de qualidade adaptativa e erros tipados (`EffectsError`). Zero dependências de OS, GPU ou DSP.
- **Application (`src/application/`)**: ports inbound/outbound, orquestradores de pipeline (`AudioPipelineOrchestrator`, `VideoPipelineOrchestrator`) e coordenador compartilhado (`EffectsCoordinator`).
- **Adapters (`src/adapters/`)**:
  - **Inbound**: SDK (`NativeMediaEffects`) e integração com `native-media-engine` (`AudioProcessor`, `VideoProcessor`, `AudioRenderReferenceSink`).
  - **Outbound**: `SonoraAudioDspAdapter` (AEC3, NS, AGC2, HPF), `TractNeuralSegmenter` (segmentação neural de pessoa 100% Rust via `tract-onnx` + MediaPipe Selfie Segmenter embarcado, idêntico em macOS, Windows e Linux), `AppleVisionSegmenter` (opcional via `PreferNpu` no macOS), `CpuVideoCompositor` (`fast_image_resize`, blur separável, background replacement/removal, color adjustments, `Rgba8`/`Bgra8`/`Nv12`/`Gray8`), `WgpuVideoCompositor` (Metal/DX12/Vulkan), `CpuHeuristicSegmenter` (apenas fallback de emergência/testes determinísticos) e probes por SO (`macos`, `windows`, `linux`).

## Exemplo de Consumo

```rust
use native_media_effects::{
    AudioControlPort, BlurIntensity, ComputePreference, NativeMediaEffects,
    NoiseSuppressionLevel, VideoControlPort,
};
use superiorteams_media_engine::AudioProcessor;

let effects = NativeMediaEffects::builder()
    .compute_preference(ComputePreference::Adaptive)
    .build()?;

effects.audio().set_echo_cancellation(true)?;
effects.audio().set_noise_suppression(NoiseSuppressionLevel::High)?;
effects.audio().set_automatic_gain(true)?;
effects.video().set_background_blur(BlurIntensity::Medium)?;

let mut audio_proc = effects.create_audio_pipeline()?;
let render_sink = effects.audio_render_reference_sink();
let mut video_proc = effects.create_video_pipeline()?;
```
