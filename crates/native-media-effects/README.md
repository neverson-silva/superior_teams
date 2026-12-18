# `native-media-effects`

SDK multimídia independente, multiplataforma, hexagonal e acelerado por hardware para processamento de áudio e vídeo em tempo real no **Superior Teams**.

## Arquitetura Hexagonal

- **Domain (`src/domain/`)**: configurações, value objects, políticas de seleção de backend por efeito, histerese de qualidade adaptativa e erros tipados (`EffectsError`). Zero dependências de OS, GPU ou DSP.
- **Application (`src/application/`)**: ports inbound/outbound, orquestradores de pipeline (`AudioPipelineOrchestrator`, `VideoPipelineOrchestrator`) e coordenador compartilhado (`EffectsCoordinator`).
- **Adapters (`src/adapters/`)**:
  - **Inbound**: SDK (`NativeMediaEffects`) e integração com `native-media-engine` (`AudioProcessor`, `VideoProcessor`, `AudioRenderReferenceSink`).
  - **Outbound**: `SonoraAudioDspAdapter` (AEC3, NS, AGC2, HPF), `TractNeuralSegmenter` (segmentação neural MediaPipe via `tract-onnx`, usada como fallback CPU multiplataforma), `OpenVinoNpuSegmenter` e `WgpuOnnxSegmenter` (aceleração de segmentação disponíveis no Linux), `AppleVisionSegmenter` (opcional via `PreferNpu` no macOS), `CpuVideoCompositor` (`fast_image_resize`, blur separável, background replacement/removal, color adjustments, `Rgba8`/`Bgra8`/`Nv12`/`Gray8`), `WgpuVideoCompositor` (Metal/DX12/Vulkan), `CpuHeuristicSegmenter` (fallback de emergência) e probes por SO (`macos`, `windows`, `linux`).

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

## Linux PipeWire + Wayland

The effects SDK can consume `AudioBlock`s captured by the native PipeWire
adapter. `process_pipewire_capture` copies a read-only PipeWire lease into an
owned block and applies the configured DSP on the caller's consumer thread;
the PipeWire audio callback does not run the effects. The render-reference
sink remains available for AEC playback blocks.

```rust,ignore
use superiorteams_media_engine::{LinuxPipeWireAudioCaptureRequest, MediaEngine};

let engine = MediaEngine::for_host();
let mut capture = engine.audio().start_microphone_capture(
    "effects-microphone",
    LinuxPipeWireAudioCaptureRequest { target_object: "<source-node-id>".into() },
)?;
let mut audio_effects = effects.create_audio_pipeline()?;
let mut video_effects = effects.create_video_pipeline()?;

if let Some(block) = capture.try_next_block() {
    let processed_audio = audio_effects.process_pipewire_capture(&block)?;
}
let processed_video = video_effects.process(captured_frame)?;
```

The video adapter maps CPU-visible PipeWire Portal, PipeWire camera and V4L2
frames before processing, preserving plane layout, row padding and timestamps.
It supports YUYV camera input through neural segmentation and CPU composition.
Unmapped packed YUYV/BGRA DMA-BUF frames are imported and converted by the
existing Vulkan compute path, then read back at the current CPU effects
boundary. Unsupported DMA-BUF format/modifier pairs return an explicit error.

On Linux, person segmentation now attempts **OpenVINO NPU → WGPU GPU → Tract
CPU**. The OpenVINO runtime is loaded dynamically at runtime; a compatible
OpenVINO installation, NPU plugin, device, and successful model warm-up are
required before the NPU is selected. WGPU uses the embedded ONNX model and a
cached GPU execution plan; the adapter must initialize and complete a warm-up
inference before selection. If either accelerator fails during a frame, the
same frame is retried by the next tier. The CPU ONNX segmenter is the final
neural fallback, with the heuristic segmenter reserved for CPU model failure.

Linux capability reporting keeps physical discovery separate from segmenter
selection: a detected `/dev/accel` node or Vulkan GPU is only a candidate. A
segmenter becomes active only after its own runtime, model, device, and warm-up
checks succeed. `linux-openvino` and `linux-wgpu-inference` are default Linux
features and can be disabled independently. The WGPU ONNX dependency raises
this crate's minimum Rust version to 1.94. These paths still require a Linux
build and validation on compatible OpenVINO/NPU and Vulkan hardware; runtime
inference has not been validated on this macOS development host.
