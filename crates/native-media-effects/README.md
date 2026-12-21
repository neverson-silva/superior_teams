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

On Linux, the shared person-segmentation pipeline attempts **OpenVINO NPU →
PP-MattingV2 CUDA → WGPU GPU → Tract CPU** when each backend is available and
initialized successfully. PP-MattingV2 implements the same
`PersonSegmentationPort` used by background blur and background replacement.
The pipeline segments each current camera frame once and gives its mask to the
selected compositor; inference and composition backends are selected
independently.

The PP-MattingV2 adapter is compiled by default on Linux x86_64, but its ONNX
model and CUDA-enabled ONNX Runtime are external runtime assets. Set
`SUPERIOR_PP_MATTING_MODEL` to the model file and `ORT_DYLIB_PATH` to the
absolute path of `libonnxruntime.so` before creating the video pipeline. The
CUDA session disables ONNX Runtime's CPU operator fallback and must initialize
and complete warm-up inference before selection. It consumes RGB float32
`NCHW` input normalized to `[-1, 1]`, validates the alpha output, and marks it
as an alpha matte so the compositor does not reinterpret it as person
confidence. If the backend is not configured or fails, adaptive selection
tries the next available backend; a frame-time failure retries that same frame
on the next configured tier.

The OpenVINO runtime is loaded dynamically; a compatible installation, NPU
plugin, device and successful warm-up are required before NPU selection. WGPU
uses the embedded ONNX model and a cached GPU execution plan. The CPU ONNX
segmenter is the final neural fallback in the Linux SDK pipeline. If it fails,
the configured failure policy applies.

Linux capability reporting keeps physical discovery separate from segmenter
selection: a detected `/dev/accel` node or Vulkan GPU is only a candidate. A
segmenter becomes active only after its own runtime, model, device, and warm-up
checks succeed. `linux-openvino`, `linux-wgpu-inference` and
`linux-cuda-matting` are default Linux features and can be disabled
independently. The WGPU path loads the embedded square ONNX weights with yscv
and runs a model-specific WGSL plan. PP-MattingV2 assets are not embedded in
this crate.

## Blur diagnostics on Linux

Debug builds only. Set `SUPERIOR_BLUR_TRACE=1` to report per-frame timings,
adapters, mask geometry, source timestamps and CPU/GPU transfer sizes on
stderr. Profiling forces synchronization between GPU stages. It affects timing.
Live capture never writes images. Optionally sample a traced development PID
with `SUPERIOR_BLUR_TRACE=1 bash tools/blur-resources.sh PID` (pidstat and
NVIDIA pmon where supported).

For controlled comparisons, debug builds also accept
`SUPERIOR_BLUR_DISABLE_JOINT_BILATERAL=1` and
`SUPERIOR_BLUR_DISABLE_TEMPORAL_MASK=1`. The first bypasses the shared RGB-guided
mask refiner for CPU and WGPU composition. The second disables the motion-gated
temporal smoothing for both blur and replacement. Neither setting affects
release builds.

For a bounded live capture, set `SUPERIOR_SEGMENTATION_DIAGNOSTICS_DIR` to a
private directory before launching a debug build. It saves at most 30 input
frames, model tensors, raw and upscaled probabilities, temporally stabilized
masks, refined alpha masks, and the composited frame. The Linux encoder also
saves the exact CPU frame passed to its encoder as `.bin` plus a metadata file.
The capture writes raw camera pixels and adds GPU readbacks/synchronization, so
use it only while diagnosing and keep the directory private. If a matching
`<sequence>-reference.png` binary mask is present, it writes an error overlay
and IoU, Dice, and boundary F-score to `segmentation-metrics.csv`.

For offline inspection, put numbered PNGs starting at `0.png` in a private
directory. The H.264 test repeats `3.png` and needs even dimensions. From this
crate run the following commands with an absolute directory path.

```sh
export SUPERIOR_BLUR_REPLAY=/path/to/private/frames
cargo test --test blur_replay replay -- --ignored --nocapture
SUPERIOR_BLUR_TRACE=1 cargo test --test blur_replay local_h264_roundtrip -- --ignored --nocapture
```

The replay writes files next to the inputs and replaces previous diagnostic
outputs. For frame 0 with GPU inference and composition, inspect `0.png`,
`0-gpu-input.png`, `0-gpu-mask.png` (unscaled sigmoid probabilities
quantized to 8 bits), `0-gpu-gpu/{refined,overlay,background,foreground}.png`
and `0-gpu-gpu.png`. The pipeline also saves
`0-pipeline-{raw,stabilized}-mask.png` and `0-pipeline-output.png` for the
replacement route. CPU inference uses the names `square` and `landscape`.
Missing accelerators print their initialization errors. The roundtrip applies
both blur and image replacement through the encoder processor, writes
`blur-preview.png` / `blur-decoded.png` and
`replacement-preview.png` / `replacement-decoded.png`, and does not connect to a
meeting.

See the [Linux blur audit and validation](linux-background-blur.md).
