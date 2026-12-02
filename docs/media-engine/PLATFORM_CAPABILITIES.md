# Matriz de capacidades por plataforma

Esta matriz descreve o **destino planejado** e evidencia separadamente o que já existe no adapter standalone. Probes de enumeração não significam que a engine já captura, processa ou transmite mídia.

| Recurso | macOS — alvo | Windows — alvo | Linux — alvo | Estado observado no app/engine |
|---|---|---|---|---|
| GPU e composição | Metal; CAMetalLayer/MetalKit; compute shaders | D3D11 como base; D3D12 somente quando uma operação mostrar ganho; DXGI/DirectComposition | Vulkan principal; EGL/OpenGL como fallback por ambiente/device | No Mac, GPUs Metal são enumeradas; planos AVFoundation NV12 são importados via `CVMetalTextureCache`, convertidos por compute e apresentados diretamente em drawable `CAMetalLayer`. A execução da prévia real durou 10 segundos e apresentou 271 frames. Isso não é benchmark nem prova de zero-copy do driver. |
| Câmera | AVFoundation; preservar CVPixelBuffer/IOSurface quando ofertado | Media Foundation; manter IMFSample/D3D surface quando disponível | V4L2 e/ou PipeWire conforme acesso real ao dispositivo e sessão | macOS enumera sem pedir permissão; `request_camera_access` solicita consentimento quando ainda não decidido. Captura autorizada entrega CVPixelBuffer NV12 1920×1080 e prévia direta em `CAMetalLayer` foi executada no Mac. Linux reporta single/multi-planar, streaming I/O, formatos e erro de enumeração; captura single-planar MMAP negocia NV12/P010/YUYV/GREY e entrega frames CPU com bytes copiados contabilizados. Testes de formato/erro passam em container headless; câmera física, PipeWire source e DMA-BUF GPU continuam pendentes. Windows ainda sem enumeração. |
| Microfone | CoreAudio HAL Output Audio Unit / `AudioUnitRender` | WASAPI | PipeWire nativo, PipeWire Pulse, PulseAudio tradicional ou ALSA conforme servidor e device detectados; JACK opcional | macOS enumera endpoints de entrada/saída e consulta TCC sem prompt. Captura HAL em F32 intercalado com pool pré-alocado e fila limitada está implementada; o teste físico opt-in passou no Mac com 187 blocos em 2 s a 48 kHz mono e zero falhas de renderização. Linux lista nodes PipeWire, consulta identidade/default endpoint Pulse, enumera placas ALSA e tenta conectar como cliente JACK sem iniciar servidor; não abre stream. |
| Reprodução | CoreAudio | WASAPI | PipeWire/servidor ativo, fallback compatível | Não implementada no standalone. |
| Áudio do sistema | ScreenCaptureKit ou Core Audio Taps conforme OS e permissão | WASAPI loopback; avaliação de loopback por processo/endpoint | PipeWire monitor/portal; fallback apenas se disponível e identificado | Windows tem caminho próprio; demais alvos usam `parec` no código auditado. |
| Captura de tela/janela | ScreenCaptureKit; integração futura com picker do sistema | Windows Graphics Capture; DXGI Desktop Duplication como fallback específico | Wayland/XWayland: XDG ScreenCast Portal + PipeWire; X11: Portal preferido, XComposite/XDamage/XShm ou readback CPU quando Portal está comprovadamente indisponível | macOS tem inventário de displays e captura ScreenCaptureKit explícita por índice, preservando o CVPixelBuffer nativo em fila limitada; teste físico opt-in passou no Mac: 56 frames NV12 1512×982 foram importados e processados por compute Metal em 2 s, sem readback nem rejeições. Não usa picker, não solicita TCC durante inventário/start, não seleciona janela e não captura áudio de sistema. Linux tem 16 cenários simulados de rota e um adapter Portal → FD PipeWire → stream que reporta frames/bytes/dimensões/formato e conta tipos reais de bloco SPA. Não pede mmap e não retém pixels nem importa para GPU. Captura direta X11 e picker real em sessão gráfica ainda não foram validados. |
| Encode de vídeo | VideoToolbox | Media Foundation hardware MFT; perfil/driver avaliado runtime | VA-API ou NVENC quando negociado e disponível; Vulkan Video opcional por capability | `MacVideoEncoder` cria sessões H.264/HEVC a partir de `CVPixelBuffer`, aplica política `PreferHardware`/`RequireHardware`/`SoftwareOnly` e consulta a propriedade real de aceleração. O teste físico ignorado por padrão foi executado manualmente no Mac: um frame H.264 (619 bytes) e um HEVC Main (25.764 bytes), com `UsingHardwareAcceleratedVideoEncoder=true` em ambos. É evidência deste Mac, não benchmark; inventário passivo continua sem criar sessão. Sondagem de codecs Linux ainda pendente. |
| Decode de vídeo | VideoToolbox | Media Foundation/D3D11VA | VA-API/NVDEC quando suportado | `MacVideoDecoder` cria sessões H.264/HEVC com política de aceleração, reconstrói a descrição CoreMedia a partir de parameter sets e publica `CVPixelBuffer` nativo em fila limitada. A volta física câmera→encode→decode passou com 1 frame H.264 e 1 HEVC Main no Mac; encoder e decoder confirmaram hardware em ambos os codecs e os frames decodificados foram importados em Metal. Ainda não há benchmark nem teste de stream longo. |
| Storage/compartilhamento de frame | CVPixelBuffer, IOSurface, CVMetalTextureCache | ID3D11Texture2D e DXGI Shared Resources | DMA-BUF/DRM PRIME com modifier e sincronização explícita | Import/export DMA-BUF ainda não implementado na engine. |
| Machine learning/efeitos | Core ML, Vision e Metal compute quando necessários | DirectML/Windows ML ou shaders | Vulkan compute ou execução CPU/SIMD | Há efeitos Rust/ML existentes; não fazem parte da engine nova ainda. |

## Regras de interpretação

- API disponível no SO não significa API usada, compilada, permitida ou funcional naquele equipamento.
- “Hardware encoder/decoder ativo” exige criar sessão e ler confirmação do backend; nome de API/flag não basta.
- “Zero-copy” não será booleano genérico: registrar CPU copy, CPU readback, GPU blit, import/export e fallback por trecho do pipeline.
- Formato de cor, bit depth, resolution/FPS, HDR, codec negociado, driver e permissão podem mudar a escolha.
- Software é um fallback de estabilidade, não um backend escondido; o relatório deve dizer quando foi ativado e por quê.

## Linux — capability matrix

Linux não é um único backend. A detecção produz uma ficha por sessão e recurso; itens não listados como implementados seguem pendentes.

| Dimensão | Capacidade a descobrir | Evidência runtime planejada |
|---|---|---|
| Sessão | Wayland, X11/Xorg ou sessão mista/XWayland | **Implementado:** conexões e extensão XWAYLAND consultadas, env vars guardadas somente como indícios. |
| Desktop/compositor | GNOME/Mutter, KDE/KWin, wlroots e outros | **Parcial:** owner DBus Mutter/KWin e protocolos wlroots anunciados; outras famílias/portal backend efetivo pendentes. |
| Portal | Interface ScreenCast, versão, backend efetivo, picker e resultado de `Start` | **Parcial:** nome/interface e versão lidos sem consentimento; sessão, picker e resultado `Start` são usados no caminho de captura. Runtime real ainda não executado em host Linux gráfico. |
| PipeWire | servidor e connection utilizável; node, formato, memória e permission | **Parcial:** connect + registry nodes com timeout; stream Portal negocia formatos raw e conta blocos por tipo SPA (`MemPtr`, `MemFd`, `DmaBuf`, `MemId`, desconhecido) sem pedir mmap. Uma interrupção de stream ativa tenta uma única sessão Portal nova. Contagem observada em sessão real, restart real do serviço, modifier, DMA-BUF importado, sincronização, import GPU e validação gráfica pendentes. |
| Áudio | PipeWire nativo, pipewire-pulse, daemon PulseAudio, ALSA/JACK | **Parcial:** nodes PipeWire, identidade/default endpoints Pulse, placas ALSA e tentativa JACK `NO_START_SERVER`; streams e teste com servidor JACK seguem pendentes. |
| Câmera | V4L2 device, permissões, formatos/FPS; PipeWire source quando usado | **Parcial:** enumera e consulta capabilities/formats; o stream single-planar usa MMAP, negocia formatos raw suportados e emite frames CPU com contagem de cópia. Não testado com câmera física; multi-planar, FPS, hotplug e PipeWire source pendentes. |
| GPU | Vulkan physical device/driver/extensions; EGL; VA-API/NVENC/NVDEC disponíveis | **Parcial:** carrega Vulkan, cria instance, enumera physical devices e lista extensões anunciadas por device. A lista identifica extensões de external FD, DMA-BUF e DRM format modifier; importação de imagem, suporte de formatos/modifiers, device lógico, EGL, codecs e frame-test continuam pendentes. |
| DMA-BUF | formato, planes, modifier, device e fences | Import/export efetivos entre API de captura, Vulkan/EGL e codec; testar sincronização e liberação. |
| Hotplug/suspend | remoção/reentrada de device, GPU, monitor e suspend/resume | Eventos de sistema e reabertura de sessão sem deadlock ou stale handles. |

### Fallback Linux por sessão

- **Wayland:** Portal é caminho preferencial para captura de tela/janela e mantém consentimento. O portal negocia uma stream PipeWire; DMA-BUF só será escolhido se format, modifier, import e sincronização forem aceitos pelo consumidor.
- **X11:** preferir portal quando disponível e útil; avaliar XComposite/XDamage para captura incremental e XShm para cópia compartilhada. Registrar quando usar captura completa/CPU.
- **Áudio:** selecionar interface nativa PipeWire se a sessão a oferecer; usar pipewire-pulse quando esse for o servidor compatível ativo; PulseAudio direto se esse daemon for o servidor; ALSA como fallback de device quando apropriado. Não inferir pela presença de um executável.
- **GPU:** escolher encoder/decoder individualmente por formato, perfil e resultado de inicialização. NVIDIA/Intel/AMD não recebem uma rota fixa só pelo vendor ID.

## Confiança e estado

Cada capacidade deve ser marcada como `Unknown`, `Advertised`, `Probed`, `Active` ou `Failed`. Uma API enumerada é apenas `Advertised`; uma sessão aberta e executando frame/stream de teste passa a `Probed`; somente a sessão usada pelo pipeline conta como `Active`.
