# Checklist de MVP por Sistema Operacional — `native-media-effects` + `native-media-engine`

Este checklist foca exclusivamente no **MVP necessário para o Superior Teams** (chamadas de áudio/vídeo com qualidade profissional, sem construir um framework genérico excessivo).

---

## 1. Contratos Compartilhados (`native-media-engine`)

- [x] **Contratos genéricos em `media-core`**: `AudioProcessor`, `VideoProcessor`, `AudioRenderReferenceSink` (sem dependência circular com `native-media-effects`).
- [x] **Hook de Render Reference**: `AudioPlaybackRenderTap` / `set_render_reference_sink` para alimentar o AEC com o áudio enviado aos alto-falantes.
- [x] **Injeção de processadores no `media-application` / `media-engine`**: suporte para registrar processadores customizados de áudio e vídeo mantendo 100% de compatibilidade com a API existente.

---

## 2. MVP macOS (Plataforma Prioritária — Apple Silicon)

| Área | Item MVP | Status | Observações |
|---|---|---|---|
| **Áudio** | AEC3 (Cancelamento de Eco) via `sonora` com render reference real | Implementado no `native-media-effects` | Processamento em blocos de 10 ms (480 samples @ 48 kHz) |
| **Áudio** | Noise Suppression (`Off`, `Low`, `High`) via `sonora` | Implementado | Complementa/unifica com `DeepFilterNet` existente |
| **Áudio** | AGC2 (Automatic Gain Control) + Limiter + High-Pass Filter | Implementado | Via `sonora::GainController2` e `HighPassFilter` |
| **Áudio** | VAD / Medição de nível RMS em tempo real | Implementado | Para indicador de microfone e noise gate |
| **Vídeo** | Segmentação de pessoa nativa (Apple Vision `VNGeneratePersonSegmentationRequest` + fallback CPU) | Implementado | Usa `objc2-vision` quando feature `vision` ativa |
| **Vídeo** | Background Blur (intensidade configurável: Low/Medium/High) | Implementado | Blur separável + máscara refinada |
| **Vídeo** | Background Replacement (imagem ou cor sólida) + Removal (alpha) | Implementado | Suporte a `Rgba8`, `Bgra8`, `Nv12`, `I420` |
| **Vídeo** | Ajustes de câmera: Brilho, Contraste, Saturação, Soft Focus | Implementado | Pipeline ordenado e configurável |
| **Vídeo** | Refinamento de máscara + Suavização temporal (anti-flicker) | Implementado | Reuso de máscara com TTL e invalidação por resolução |
| **Compute** | Detecção de hardware (Apple Silicon, NEON, Metal, ANE/Core ML) | Implementado | Separação entre detectado, elegível e ativo |
| **Compute** | Política adaptativa com histerese e fallback automático | Implementado | `NPU → GPU → CPU → Bypass` |
| **UI (`superior_gpui`)** | Conectar `MeetingEffectsPanel` e `MeetingLive` ao `native-media-effects` | Pendente no app | Fora do escopo imediato dos crates de mídia, pronto para consumo |

---

## 3. MVP Windows (Best Effort + Compilação Verificada)

| Área | Item MVP | Status | Observações |
|---|---|---|---|
| **Áudio** | AEC3 + NS + AGC2 + HPF via `sonora` (CPU SIMD SSE/AVX) | Implementado (Portável) | Mesma implementação Rust pura; independe de WASAPI |
| **Áudio** | `CallAudioPort` / WASAPI capture + playback + render reference no `native-media-engine` | Pendente no `media-platform/windows` | Atualmente `windows.rs` só tem `MediaFoundation` câmera/codecs e `GraphicsCapture` |
| **Vídeo** | Compositor CPU SIMD (`fast_image_resize` + blur/replacement/color) | Implementado (Portável) | Funciona sem GPU |
| **Vídeo** | Compositor GPU via `wgpu` (DirectX 12) | Adapter `gpu` opcional | Via `wgpu` feature |
| **Vídeo** | Segmentação via `ort` (DirectML / OpenVINO / QNN / Windows ML) | Adapter `ort` / `bgmatte` opcional | Requer modelo ONNX e feature `ort` |
| **Compute** | Detecção de CPU SIMD (`x86_64` SSE/AVX2, `aarch64` NEON) e probe de DLLs DX12/DirectML/OpenVINO/QNN/CUDA (`probe_windows_runtimes`) | Implementado (`platform/windows.rs`) | Suíte real pronta em `tests/windows_real_tests.rs` (pendente execução em runner Windows) |

---

## 4. MVP Linux (Best Effort + Compilação Verificada)

| Área | Item MVP | Status | Observações |
|---|---|---|---|
| **Áudio** | AEC3 + NS + AGC2 + HPF via `sonora` (CPU SIMD SSE/AVX/NEON) | Implementado (Portável) | Funciona em PipeWire/PulseAudio/ALSA |
| **Áudio** | `CallAudioPort` no `native-media-engine` conectando PipeWire capture/playback + render reference | Pendente no `media-platform/linux` | `PipeWireAudioCapture` e `PipeWireAudioPlayback` já existem, falta `CallAudioPort` |
| **Vídeo** | Compositor CPU SIMD (`fast_image_resize`) | Implementado (Portável) | Funciona em ambientes headless/sem GPU |
| **Vídeo** | Compositor GPU via `wgpu` (Vulkan) | Implementado (`gpu` feature) | Compute shader WGSL real, compatível com Vulkan DRM |
| **Vídeo** | Segmentação via `ort` (OpenVINO / CUDA / CPU) | Adapter `ort` / `bgmatte` opcional | Fallback automático para CPU |
| **Compute** | Detecção de CPU SIMD, `/dev/dri`, `/dev/nvidia0`, `/dev/accel` (Intel NPU), Wayland/X11/headless (`probe_linux_runtimes`) | Implementado (`platform/linux.rs`) | Suíte real pronta em `tests/linux_real_tests.rs` (pendente execução em runner Linux) |
