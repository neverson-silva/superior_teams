# Pesquisa de tecnologias do motor multimídia

**Estado:** comparação inicial para uma engine independente, feita depois da auditoria estática. Escolhas de transporte e renderização continuam condicionadas a provas de conceito e medições. Nenhum benchmark foi executado nesta etapa.

## Conclusão provisória

Construir primeiro uma engine Rust independente, em um workspace próprio dentro do repositório, é o destino desta fase. Ela não deve depender de Tauri, React, Zustand, `calling`, `session`, Graph ou sinalização Teams. Um harness/lab independente será sua primeira forma de execução; não haverá integração à aplicação até os critérios da engine serem cumpridos.

O app existente fica como referência de interoperabilidade: ele usa `libwebrtc` nativo, não `RTCPeerConnection` do WebView para as chamadas. A nova engine deve definir um contrato de transporte substituível e manter adaptadores/test doubles para desenvolvimento local. Compatibilidade Teams entra em fase posterior; não se deve importar a sinalização privada do app para o primeiro milestone da engine.

Não há base para selecionar `str0m`, `webrtc-rs`, GStreamer ou RTP implementado à mão como transporte definitivo antes de testes reais. A sinalização atual do app é privada; conformidade genérica WebRTC não comprova compatibilidade com ela.

## Transporte RTC

| Opção | O que a fonte primária confirma | Consequência para este projeto |
|---|---|---|
| Fork nativa atual de libwebrtc | É o motor já chamado pela aplicação. Tem `PeerConnection`, ICE, tracks, negociação SDP, transporte e integração de captura/áudio/codec. O source local contém customizações de sinalização, vídeo e áudio usadas pelo `calling`. | É a única candidata com fluxo Teams existente no código. Preservar enquanto se mede/valida alternativa. Atualizar, compilar ou reutilizar componentes ainda depende de resolver o source local ignorado pelo Git. |
| [`str0m`](https://github.com/algesten/str0m) | A implementação é sans-I/O, sem threads internos; a tabela do projeto lista ausência de captura, encode/decode, render de áudio, adaptive jitter buffer, TURN e enumeração de interfaces. O README diz que P2P é menos exercitado que SFU. | Boa opção de transporte controlável quando a aplicação aceita possuir socket/ICE/TURN e integrar cada codec/captura. Não substitui sozinho o motor atual. Para este projeto, seria necessário implementar os elementos ausentes e comprovar SDP/ICE/RTCP/Teams. |
| [`webrtc-rs`](https://github.com/webrtc-rs/webrtc) | Projeto descreve implementação async-friendly em Rust. A linha de release anunciada no upstream inclui a série `0.21` pre-1.0; a API ainda não é estável. | Traz uma API PeerConnection conhecida e Rust no transporte, mas a fonte consultada não demonstra captura, renderização, APIs nativas por OS ou compatibilidade com o signaling Teams deste app. Exige prova de interoperabilidade e plano de codec/captura/render. |
| [`GStreamer webrtcbin`](https://gstreamer.freedesktop.org/documentation/webrtc/) | O upstream diz implementar a maior parte da API W3C PeerConnection, com offer/answer, SDP, tracks e transporte ICE/DTLS. É parte do plugin `webrtc` da distribuição GStreamer. | Pode reduzir o trabalho de construir pipelines de áudio/vídeo e usar elementos nativos, mas adiciona runtime/plugins/empacotamento C e outra superfície de integração Rust. Não prova compatibilidade com signaling privado ou extensão SDP do Teams. Deve ser POC comparativa, não substituição assumida. |
| RTP/RTCP, ICE, DTLS-SRTP próprios | É tecnicamente possível compor protocolos e codecs, mas o código atual depende também de controle de congestionamento, retransmissões, jitter buffer, simulcast/slots, relay e renegociação. | Implementação do zero tem maior risco de regressão e interoperabilidade. Não iniciar sem evidência de requisito que as engines não atendam e um suite de interop equivalente. |

As conclusões sobre ausência de recursos em `str0m` e maturidade de `webrtc-rs` vêm dos READMEs/releases dos próprios projetos; os projetos podem evoluir. Verificar novamente na data de uma POC e fixar versões/commits nessa etapa.

## Microsoft Teams e Graph

O código deste aplicativo usa Graph para algumas operações de identidade/conteúdo, mas os convites e a negociação media atual passam por Trouter, Flightproxy `/api/v2/epconv` e `/api/v2/ep`, SDP `application/sdp-ngc-1.0` e TURN Teams. Essa dependência é visível no código local; não é equivalente à API Graph de criação de chamada.

A documentação da Microsoft para bot com acesso a mídia em tempo real exige `Microsoft.Graph.Communications.Calls.Media` em .NET/C# e hospedagem Windows Server/Azure; descreve o modelo de bot/VM, e não uma biblioteca RTC nativa multiplataforma para o cliente desktop. Consulte [requisitos de application-hosted media bots](https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/requirements-considerations-application-hosted-media-bots), [conceitos de mídia em tempo real](https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/real-time-media-concepts) e [Graph Cloud Communications](https://learn.microsoft.com/en-us/graph/cloud-communications-get-started).

**Implicação:** não substituir a sinalização/TURN/SDP atuais por Graph nem assumir que outra engine vai funcionar por ser “WebRTC compliant”. O gate é teste de chamada real autorizada cobrindo individual, grupo, reunião, renegociação, screen share, reconexão, roster e encerramento.

## Captura e composição por sistema operacional

### macOS

- [ScreenCaptureKit](https://developer.apple.com/documentation/screencapturekit) fornece streams de tela/áudio com `CMSampleBuffer` e recomenda o picker de sistema; requer consentimento de gravação de tela.
- [AVFoundation](https://developer.apple.com/documentation/avfoundation/setting-up-a-capture-session) é a camada natural para câmera e `AVCaptureSession`.
- [VideoToolbox](https://developer.apple.com/documentation/videotoolbox) expõe encode/decode por sessões e buffers CoreVideo. Uma configuração pode permitir ou exigir acelerador, mas isso não prova qual caminho rodou; as propriedades `UsingHardwareAcceleratedVideoEncoder/Decoder` devem alimentar telemetria de runtime.
- A direção desejada para a engine standalone é manter `CVPixelBuffer`/IOSurface e textura Metal entre captura, efeitos, codec e render, evitando readback CPU. Essa possibilidade precisa de POC no `media-engine-lab`; a fork do app atual apenas linka frameworks e converte frames no caminho observado.

### Windows

- [Windows.Graphics.Capture](https://learn.microsoft.com/en-us/windows/uwp/audio-video-camera/screen-capture) usa `GraphicsCaptureItem` e `Direct3D11CaptureFramePool`; seu modelo de consentimento/picker e objetos de superfície dão base para manter o frame no D3D.
- [WASAPI](https://learn.microsoft.com/en-us/windows/win32/coreaudio/wasapi) controla endpoints e streams; [WASAPI loopback](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording) captura o mix de saída e define requisitos de modo compartilhado.
- [Media Foundation D3D-aware MFT](https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-aware-mfts) pode processar superfícies D3D e habilitar DXVA. Ainda deve ser medido versus o encoder libwebrtc existente e codecs efetivamente negociados pelo Teams.
- `WebviewWindow` do Tauri expõe `HWND` no Windows, mas esse handle não resolve por si só child-view, input, z-order, clip, HiDPI ou sincronização com WebView.

### Linux

- [ScreenCast Portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) cria uma sessão consentida, seleciona a fonte e entrega nodes PipeWire/FD. [A configuração `portals.conf`](https://flatpak.github.io/xdg-desktop-portal/docs/portals.conf.html) escolhe backend por desktop/interface; ambientes GNOME, KDE, wlroots e outros têm backends distintos. Detectar `WAYLAND_DISPLAY` não identifica qual backend está ativo ou funcional.
- PipeWire implementa tipos de buffer `MemPtr`, `MemFd` e DMA-BUF. [A documentação de DMA-BUF](https://docs.pipewire.org/devel/page_dma_buf.html) exige negociar formato/modifier e sincronização; alerta que DMA-BUF não pode ser tratado como memória linear via `mmap` e recomenda importar com API gráfica (EGL/Vulkan/VA-API). Portanto, “PipeWire presente” não implica zero-copy.
- O binding Rust [`v4l` 0.14](https://docs.rs/crate/v4l/0.14.0/source/src/lib.rs) expõe a API high-level `MmapStream` para V4L2 single-planar. O adapter da engine usa leases nativos MMAP e `VIDIOC_EXPBUF` no caminho single-planar; para câmeras multi-planar, usa ioctls raw para negociar formato/FPS, mapear cada plano, enfileirar/dequeuear buffers e liberar os leases. Os contratos de layout/metadados multi-planar passaram, mas não há câmera multi-planar neste host para validar streaming ou importação Vulkan de vários planos.
- [PipeWire PulseAudio replacement](https://docs.pipewire.org/1.4/page_man_pipewire-pulse_1.html) é um servidor de compatibilidade; um cliente Pulse pode estar conectado a PipeWire sem o app falar o protocolo nativo. Seleção runtime precisa distinguir servidor real, API cliente, política/session manager e captura disponível.
- [ALSA para Rust](https://docs.rs/alsa/latests/alsa/) enumera placas e hints PCM; o probe da engine só enumera placas, sem abrir PCM. [JACK para Rust](https://docs.rs/jack/latests/jack/) usa `NO_START_SERVER` para detectar servidor acessível sem tentar iniciá-lo; conectar o cliente não cria stream de áudio.
- A engine usa [`ash`](https://docs.rs/ash/latests/ash/struct.Entry.html) para carregar dinamicamente o loader Vulkan e consultar physical devices. O probe cria e destrói um device lógico e uma queue compatível; isso confirma somente a criação básica e não prova sessão de processamento, encode/decode acelerado ou import DMA-BUF.
- A estratégia deve respeitar portal/consentimento em Wayland. Em X11, considerar captura X11 própria como fallback quando autorizada; medir XShm/XComposite/XDamage e custo de conversão. Não tratar variável de sessão como teste suficiente.

## Integração futura do renderer à janela do app

Esta seção pertence somente à fase futura de integração. Tauri documenta acesso ao `NSView`/`NSWindow` em macOS, `HWND` no Windows e `gtk_window()` no Linux ([API Rust `WebviewWindow`](https://docs.rs/tauri/latests/tauri/webview/struct.WebviewWindow.html)). Isso permite investigar uma surface nativa na mesma janela, mas não prova integração correta com scroll, clipping, transparência, transformações CSS, vários tiles, fullscreen, PiP, monitores ou z-order. A engine deve primeiro validar renderização no seu próprio laboratório sem WebView.

Quando a engine standalone estiver validada, três arquiteturas poderão ser comparadas numa POC do host:

1. Child view nativa por tile e layout sincronizado com a UI (melhor candidato para caminho nativo por OS; forte custo de coordenação/geometry).
2. Surface(s) nativa(s) agregada(s) sob a camada de controles WebView (menos views, composição própria de tiles e tratamento de hit testing).
3. Textura compartilhada com o renderer do WebView (pode facilitar composição visual, mas requer extensão de GPU/surface e validação de cópias; não presumir zero-copy).

O caminho atual via `meeting-media://` é parte do app de referência e não atende ao objetivo futuro de remover processamento por pixel no JavaScript; ele não é uma dependência nem um requisito do laboratório da engine.

## Áudio e processamento

- O código já usa o APM da fork libwebrtc para AEC/AGC/HPF/NS e contém uma etapa opcional DeepFilterNet. O callback de áudio tem orçamento e desativa o estágio quando excedido, mas falta telemetria por dispositivo/OS e prova de qualidade/latência.
- CPAL oferece abstração de captura/saída, mas não substitui por si só integração nativa de loopback ou uma seleção PipeWire/CoreAudio/WASAPI. O caminho atual usa ADM nativo como normal, custom WASAPI de loopback em Windows e `parec` nos alvos não-Windows quando requer loopback.
- RNNoise/DeepFilterNet/APM devem ser comparados por qualidade, latência, consumo, licença, alocação por callback e interoperabilidade; não acumular os três sem profiling. `AudioWorklet`/Web Audio devem sair do fluxo de reunião, inclusive o teste do pré-ingresso.

## Critérios técnicos para a arquitetura seguinte

1. Engine compila, roda e é testável sem Tauri, React, Graph ou sessão Teams.
2. Separar contratos Rust comuns de backends `macOS`, `Windows` e `Linux`, sem reduzir capacidades ao menor denominador comum.
3. Fazer capability probe em runtime e manter, por recurso, motivo da escolha, alternativas, estado de permissão e fallback.
4. Não declarar hardware ativo por `cfg`, framework linkado ou nome de backend: confirmar a sessão/encoder e exportar estatísticas.
5. Rodar testes host/mock no Mac e preparar integrações Windows/Linux; os testes de hardware desses sistemas ficam para execução manual posterior, sem bloquear a implementação dos backends.
6. Medir CPU/GPU/memória/energia/latência/frames e transferências de surface na engine isolada antes de qualquer integração com o app.
7. Só depois conectar transporte/sinalização Teams e integrar a engine à aplicação existente.

## Fontes primárias consultadas

- [str0m README e tabela de recursos](https://github.com/algesten/str0m/blob/main/README.md)
- [webrtc-rs README](https://github.com/webrtc-rs/webrtc) e [releases](https://github.com/webrtc-rs/webrtc/releases)
- [GStreamer `webrtcbin`](https://gstreamer.freedesktop.org/documentation/webrtc/)
- [Apple ScreenCaptureKit](https://developer.apple.com/documentation/screencapturekit), [CoreAudio process taps](https://developer.apple.com/documentation/coreaudio/capturing-system-audio-with-core-audio-taps), [AVFoundation capture session](https://developer.apple.com/documentation/avfoundation/setting-up-a-capture-session), [VideoToolbox](https://developer.apple.com/documentation/videotoolbox)
- [Windows Graphics Capture](https://learn.microsoft.com/en-us/windows/uwp/audio-video-camera/screen-capture), [WASAPI](https://learn.microsoft.com/en-us/windows/win32/coreaudio/wasapi), [WASAPI loopback](https://learn.microsoft.com/en-us/windows/win32/coreaudio/loopback-recording), [D3D-aware MFT](https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-aware-mfts)
- [XDG ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html), [portal backends](https://flatpak.github.io/xdg-desktop-portal/docs/portals.conf.html), [PipeWire DMA-BUF](https://docs.pipewire.org/devel/page_dma_buf.html)
- [`ash` Vulkan dynamic loader](https://docs.rs/ash/latests/ash/struct.Entry.html)
- [Tauri `WebviewWindow`](https://docs.rs/tauri/latests/tauri/webview/struct.WebviewWindow.html)
- [Microsoft Graph media bots](https://learn.microsoft.com/en-us/microsoftteams/platform/bots/calls-and-meetings/requirements-considerations-application-hosted-media-bots)
