# Auditoria — `native-media-engine` e `superior_gpui`

Data: 2026-12-11  
Escopo: `crates/native-media-engine` e `crates/superior_gpui`

## 1. Estrutura do `native-media-engine`

Workspace em `crates/native-media-engine/Cargo.toml` (`edition = "2024"`, `resolver = "3"`, `rust-version = "1.87"`):

| Crate | Responsabilidade | Dependências principais |
|---|---|---|
| `superiorteams-media-core` | Tipos neutros (`VideoFrame`, `AudioBlock`, `Clock`, `Metrics`, `Session`) | `crossbeam-queue`, `serde` |
| `superiorteams-media-application` | Ports e services (`AudioService`, `CameraService`, `VideoService`, `ScreenSharingService`) | `superiorteams-media-core` |
| `superiorteams-media-platform` | Adapters nativos por SO (macOS, Linux, Windows) | Bindings nativos por `cfg(target_os)` |
| `superiorteams-media-engine` | Fachada pública (`NativeMediaEngine`) e composition root | `media-core`, `media-application`, `media-platform` |
| `superiorteams-media-engine-lab` | Binário de diagnóstico e benchmark | `media-engine`, `winit` |

## 2. Representação de Vídeo e Áudio

### Vídeo (`crates/media-core/src/frame.rs`)
- `PixelFormat`: `Bgra8`, `Rgba8`, `Rgba16Float`, `Nv12`, `P010`, `Yuyv`, `Gray8`.
- `VideoFormat`: `pixel_format`, `width`, `height`, `planes: Vec<VideoPlaneLayout>` (`offset: Option<usize>`, `row_stride`, `rows`), `colorimetry`, `bit_depth`.
- `VideoFrameMetadata`: `sequence`, `timestamp_ns`, `clock_domain` (`TimestampClockDomain`), `format`.
- `VideoFrame`: `metadata` + `FrameStorage::Cpu(Arc<[u8]>)` ou `FrameStorage::Native(Arc<dyn NativeFrameResource>)`.
- Recursos nativos concretos:
  - macOS: `MacCoreVideoPixelBuffer` (`CVPixelBuffer` / `IOSurface`) em `media-platform/src/macos/core_video.rs`.
  - Linux: `LinuxVulkanDmaBufVideoFrame`, `LinuxPortalNativeVideoFrame`, `LinuxPipeWireNativeVideoFrame`, `LinuxV4l2NativeVideoFrame`.
  - Windows: `WindowsGraphicsCaptureFrameResource`, `MediaFoundationCameraFrame`, `MediaFoundationCodecFrame` (`ID3D11Texture2D`).

### Áudio (`crates/media-core/src/audio.rs`)
- `AudioFormat`: `sample_rate_hz: u32`, `channels: u16` (`1..=32`). Formato canônico: **PCM `f32` interleaved**.
- `AudioBlockMetadata`: `sequence`, `timestamp_ns`, `clock_domain`, `format`, `frames_per_channel`.
- `AudioBlock`: `AudioBlockStorage::Owned(Vec<f32>)` ou `AudioBlockStorage::Native(Arc<dyn NativeAudioSamples>)`.
- `AudioBlockQueue`: fila bounded baseada em `crossbeam_queue::ArrayQueue`.
- `AudioFormatConverter` e `StreamingAudioConverter`: reamostragem linear sem alocação e conversão de canais.

## 3. Lacunas Identificadas para Efeitos e MVP

1. **Ausência de contratos genéricos de processamento (`AudioProcessor` / `VideoProcessor`) em `media-core`**:
   - Atualmente existem apenas `VoiceProcessingSettings` (acoplado ao `VoiceNoiseSuppressor` macOS) e `VideoProcessingSettings` (acoplado ao `MacMetalVideoProcessor` macOS).
   - `native-media-engine` precisa expor traits genéricas em `media-core` para que `native-media-effects` as implemente sem dependência circular.
2. **Ausência de Render Reference para AEC**:
   - `VoicePlayback` e `AudioPlaybackPort` não possuem hook/sink para entregar o áudio reproduzido (far-end) ao pipeline de captura/AEC.
   - Sem render reference real, não é possível fazer Acoustic Echo Cancellation (AEC3).
3. **Ausência de AEC e AGC**:
   - macOS usa `HAL Output` Audio Unit (sem `VoiceProcessingIO`) e `VoiceNoiseSuppressor` (DeepFilterNet3 via `vendor/deep_filter`).
   - Linux e Windows não possuem `CallAudioPort` nem `VideoIoPort` implementados (`Unavailable` em `media-platform/src/adapters.rs`).
4. **Integração no `superior_gpui`**:
   - `MeetingEffectsPanel` (`ui/meeting/meeting_effects_panel.rs`) e `MeetingLive` (`ui/meeting/meeting_live.rs`) possuem controles de UI (blur, background, brightness, soft focus, auto framing, noise suppression, music mode), mas `AppRoot::handle_meeting` (`ui/app/root/meeting.rs`) descarta essas ações com no-op.
   - `LocalVideoWorker` e `VoiceIoWorker` (`application/meeting_call.rs`) não aplicam efeitos nem trocam dispositivos dinamicamente.
