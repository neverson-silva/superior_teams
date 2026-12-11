# Relatório Final de Auditoria Adversarial e Hardening — `native-media-effects`

**Host de validação:** Apple M4 · macOS 27.2.1 (`26B131`) · `rustc 1.100.1`  
**Escopo de execução física:** macOS (Apple Silicon). Windows e Linux: código portável implementado e verificado estaticamente, sem execução física neste host.

---

## 1. Bugs Reais Encontrados e Corrigidos na Auditoria Adversarial

1. **`WgpuVideoCompositor` delegava para CPU apesar de inicializar `wgpu::Device`**:
   - **Problema:** a primeira versão criava o device/queue e retornava `HardwareBackend::Metal`/`Wgpu`, mas executava `self.cpu_fallback.compose(...)`.
   - **Correção:** implementado compute shader WGSL real (`@compute @workgroup_size(8, 8, 1)`) em `src/adapters/outbound/video/wgpu_compositor.rs` com reutilização de buffers GPU por resolução, diagnóstico independente (`GpuExecutionDiagnostics { adapter_name, backend_api, is_hardware_gpu, gpu_dispatches, cpu_fallbacks }`) e execução real na GPU Metal (`Apple M4`).
2. **Aliasing de passo par no blur WGSL (`r = 12, step = 4`)**:
   - **Problema:** detectado pelo teste de pixels em checkerboard — passos pares faziam aliasing apenas nos pixels brancos.
   - **Correção:** kernel denso (`step = 1`, `r <= 6`) no shader WGSL, validado numericamente nos pixels de saída.
3. **Cache de máscara quebrava quando a resolução da máscara diferia do frame (`AppleVisionSegmenter` 512×384 vs frame 160×120)**:
   - **Problema:** `VideoPipelineOrchestrator::obtain_mask` comparava `cached.width == frame.width`, causando `mask_cache_hits = 0` e 300 inferências em 300 frames.
   - **Correção:** rastreamento de `cached_frame_dims: Option<(u32, u32)>`; `mask_cache_hits` subiu de `0` para `225/300` (75% hit rate) e o tempo do soak test caiu de `3549 ms` para `1148 ms` (**3,1× mais rápido**).
4. **`WgpuVideoCompositor` ignorava máscaras com resolução diferente do frame**:
   - **Problema:** `if m.width == w && m.height == h` definia `has_mask = 0` para máscaras do Apple Vision (512×384 em frames 160×120).
   - **Correção:** redimensionamento da máscara antes do upload para o buffer GPU.
5. **Alocações de heap por chunk de 10 ms no áudio real-time**:
   - **Problema:** `sonora_adapter.rs` alocava `Vec<&[f32]>` / `Vec<&mut [f32]>` a cada chunk e `AudioRenderReferenceBridge::drain_into` alocava `Vec<AudioBlock>` por chamada.
   - **Correção:** arrays na stack para mono/estéreo e scratch buffer pré-alocado em `AudioEffectsProcessor`. Validado por `#[global_allocator]` thread-local: **`0` alocações em steady-state**.
6. **Configurações aceitas mas ignoradas (`voice_isolation`, `auto_framing`)**:
   - **Correção:** `set_voice_isolation(true)` agora retorna `Err(EffectsError::UnsupportedEffect(...))` explicitamente; `auto_framing` foi implementado com crop guiado por bounding-box da máscara + resize SIMD e validado numericamente.

---

## 2. Matriz de Evidências Independentes

| Critério | Evidência Coletada | Status |
|---|---|---|
| **Arquitetura hexagonal** | `tests/architecture_audit_tests.rs` lê todos os `.rs` de `src/domain/` e `src/application/` e valida zero imports proibidos (`sonora`, `wgpu`, `objc2`, `unsafe`, `cfg(target_os)`). | **VERIFIED** |
| **GPU (macOS Metal)** | `tests/gpu_and_macos_tests.rs` (`--release --features "gpu vision"`): `adapter='Apple M4', api=Metal, hw_gpu=true, dispatches=2, cpu_fallbacks=0, blur_us=3595us` + validação numérica de pixels (blur + solid replacement). | **HARDWARE TESTED (macOS)** |
| **NPU / Apple Vision (macOS)** | `tests/gpu_and_macos_tests.rs` (`AppleVisionSegmenter` / `VNGeneratePersonSegmentationRequest`): `mask=512x384, inferences=2, cold_ms=117ms, warm_us=12824us`. Reporta honestamente: `Actual accelerator usage: Unknown / Apple Vision managed` (sem falsa alegação de ANE exclusivo). | **HARDWARE TESTED (macOS)** |
| **Real-time Audio (Alocações e Latência)** | `tests/realtime_audio_tests.rs` com `#[global_allocator]` thread-local (200 blocos 10 ms @ 48 kHz, AEC3+NS+AGC2+HPF): **`allocs = 0`**, **`P50 = 128 µs`**, **`P95 = 194 µs`**, **`P99 = 252 µs`** (meta < 2000 µs). | **VERIFIED** |
| **Cancelamento de eco (AEC3)** | `tests/audio_tests.rs`: sinal far-end banda larga + eco com atraso de 50 ms + render reference -> atenuação > 60% do eco. | **VERIFIED** |
| **Noise suppression & AGC2** | `tests/audio_tests.rs`: ruído branco estacionário atenuado > 50% (RMS); sinal baixo amplificado > 1,5× pelo AGC2. | **VERIFIED** |
| **Blur / Replacement / Removal / Auto-framing** | `tests/video_tests.rs` e `tests/fallback_and_soak_tests.rs`: validação numérica de pixels em `Rgba8` (com padding stride), `Bgra8`, `Nv12` e `Gray8`. | **VERIFIED** |
| **Fallback e Fail-Closed** | `tests/application_tests.rs`: injeção de falha em `AudioDspPort` e `PersonSegmentationPort`, transição para `EffectStatus::Fallback` e modo privacidade `fail_closed`. | **VERIFIED** |
| **Zero-copy (avaliação honesta)** | Frames `FrameStorage::Cpu` sofrem 1 upload + 1 readback no `WgpuVideoCompositor` e 1 cópia para `CVPixelBuffer` no `AppleVisionSegmenter`. Zero-copy real exige entrada `CVPixelBuffer`/`IOSurface` direta via `CVMetalTextureCache` (ainda não ligado no `WgpuVideoCompositor`). | **PARTIAL / DOCUMENTED** |
| **Memory safety (`unsafe`)** | Blocos `unsafe` confinados exclusivamente a `adapters/outbound/platform/macos.rs` (Vision/CoreVideo), `adapters/outbound/video/wgpu_compositor.rs` (RawWaker no-op) e `tests/realtime_audio_tests.rs` (GlobalAlloc). Zero `unsafe` em `domain/` e `application/`. | **VERIFIED** |
| **Soak Test** | `tests/fallback_and_soak_tests.rs` (300 frames vídeo + 300 blocos áudio com Vision + Metal + Sonora): `1148 ms`, `seg_runs=75`, `mask_cache_hits=225`, reconfiguração dinâmica em tempo real sem panics. | **VERIFIED** |
| **Integração `native-media-engine`** | `tests/engine_integration_tests.rs` + `CoreAudioVoiceCapture::set_audio_processor` + `CoreAudioVoicePlayback::set_render_reference_sink` + `superiorteams-media-engine-tests` (29/29). | **VERIFIED** |
| **Windows / Linux** | Código portável (`sonora`, `CpuVideoCompositor`, `WgpuVideoCompositor`, `platform/windows.rs`, `platform/linux.rs`) implementado; **não executado fisicamente** neste host macOS. | **IMPLEMENTED / NOT HARDWARE TESTED** |
