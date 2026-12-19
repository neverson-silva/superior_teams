# Auditoria — `native-media-engine` e `desktop`

Data: 2026-12-11  
Escopo: `crates/native-media-engine` e `crates/desktop`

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

## 3. Estado Atual e Lacunas para Efeitos e MVP

1. **Separação entre captura e processamento de áudio**:
   - O fluxo atual de chamadas expõe `AudioProcessor` pela porta `VoiceCapture`; o consumidor instala o processador depois de abrir a captura.
   - O desktop injeta o pipeline de `native-media-effects`, mantendo captura e DSP em camadas separadas.
2. **Render Reference para AEC**:
   - `VoicePlayback` oferece `set_render_reference_sink`; o desktop conecta a reprodução ao pipeline de efeitos durante a chamada.
3. **Processamento de áudio e disponibilidade por plataforma**:
   - O pipeline de áudio do app usa `sonora` para AEC, supressão de ruído, AGC e filtro passa-altas; não há supressor neural de áudio integrado.
   - macOS usa CoreAudio e Linux usa PipeWire para o fluxo de chamada; a captura de chamada em Windows continua indisponível.
4. **Integração no `desktop`**:
   - `MeetingEffectsPanel` (`ui/meeting/meeting_effects_panel.rs`) e `MeetingLive` (`ui/meeting/meeting_live.rs`) possuem controles de UI (blur, background, brightness, soft focus, auto framing, noise suppression, music mode), mas `AppRoot::handle_meeting` (`ui/app/root/meeting.rs`) descarta essas ações com no-op.
   - `LocalVideoWorker` e `VoiceIoWorker` (`application/meeting_call.rs`) não aplicam efeitos nem trocam dispositivos dinamicamente.

## Atualização posterior — 2026-12-18

- A supressão neural foi integrada ao pipeline de captura pelo crate publicado `deep-filter-rt` (DeepFilterNet3), sem dependência local em `vendor/`.
- O adapter inicializa o modelo antes de abrir a captura e o aplica a quadros mono de 10 ms/48 kHz. Sonora continua responsável pelo APM e pela supressão de fallback; formato incompatível, falha do modelo e orçamento de processamento excedido são reportados como degradação.
- As observações das seções acima descrevem o estado encontrado na data desta auditoria e não foram reescritas como se fossem verificações atuais.
