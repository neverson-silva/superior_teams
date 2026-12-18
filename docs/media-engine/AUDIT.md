# Auditoria estática do motor multimídia

**Status:** Fase 1 — auditoria estática do app existente, usada como referência para projetar uma engine independente.
**Escopo desta revisão:** fontes TypeScript/React e Rust, comandos Tauri, manifestos Cargo/npm, código local do motor RTC e referências às APIs multimídia.
**Limites:** antes desta auditoria, uma execução indevida de `npm run tauri -- dev` iniciou o Vite e compilou/iniciou o binário; encerrei essa instância após sua correção. Durante a auditoria não reabri o app, não executei testes, não entrei em uma chamada e não medi CPU/GPU/latência. Este documento descreve o que o código indica; não prova funcionamento ou performance em runtime.

## Resumo executivo

O fluxo de chamada já roda fora do WebView: a aplicação chama `calling::CallEngine` em Rust, que usa a fork local de `libwebrtc`/`webrtc-sys` com núcleo C++. A captura de câmera e tela, o transporte RTC, o processamento de áudio e o recebimento dos frames acontecem no lado nativo. Portanto, “usa WebRTC” aqui não significa que a reunião esteja implementada com `RTCPeerConnection` do navegador.

O principal vazamento do media plane para a UI está na apresentação do vídeo: frames convertidos em memória da CPU atravessam um protocolo URI customizado do Tauri e chegam ao React como `ArrayBuffer`; então o WebView os carrega em WebGL ou converte no CPU para canvas 2D. O teste de microfone do pré-ingresso também usa `getUserMedia` e Web Audio. Não encontrei captura de câmera, áudio da chamada ou peer connection de produção no React.

Há ainda um bloqueio de reprodutibilidade: `src-tauri` depende de crates em `rusty-teams-main/`, e o `.gitignore` da raiz ignora essa árvore. Os fontes de `calling`, `session`, `chatsvc` e das forks de WebRTC não aparecem como arquivos rastreados pelo Git. Um clone do repositório não recebe essas dependências locais.

## Fluxo atual da chamada

| Etapa | O que o código faz | Onde verificar |
|---|---|---|
| Inicialização e identidade | `CallEngine::start` conecta ao Realtime/Trouter, espera o endpoint, consulta `/me` no Graph e inicia tarefas de roteamento e prefetch do relay. | [`engine.rs`](../../rusty-teams-main/crates/calling/src/engine.rs), [`signaling.rs`](../../rusty-teams-main/crates/calling/src/signaling.rs) |
| Resolver/entrar na reunião | O Tauri resolve os dados de reunião ou o link, cria `CallSpec::Meeting` e inicia chamada com ou sem câmera. | [`meeting_call.rs`](../../src-tauri/src/application/meeting_call.rs#L603) |
| Sinalização | A fork Rust envia convites, SDP e atualizações para endpoints Teams/Flightproxy e recebe callbacks pelo Realtime/Trouter. | [`signaling.rs`](../../rusty-teams-main/crates/calling/src/signaling.rs#L18) |
| Negociação/ICE | `peer_sdp.rs` cria peer connection nativa via bindings, negocia SDP, coleta candidatos ICE e configura o relay TURN retornado pelo serviço Teams. DTLS-SRTP é fornecido pelo motor WebRTC. | [`peer_sdp.rs`](../../rusty-teams-main/crates/calling/src/call/peer_sdp.rs), [`relay.rs`](../../rusty-teams-main/crates/calling/src/relay.rs) |
| Dispositivos | Câmeras vêm de `nokhwa`; entradas/saídas de áudio são enumeradas pelo Audio Device Module do motor. O watcher de dispositivos atualiza seleção e fallbacks durante a chamada. | [`camera.rs`](../../rusty-teams-main/crates/calling/src/camera.rs), [`devices.rs`](../../rusty-teams-main/crates/calling/src/devices.rs), [`call/mod.rs`](../../rusty-teams-main/crates/calling/src/call/mod.rs) |
| Câmera local | `nokhwa` captura em thread. NV12/YUYV são convertidos para I420; MJPEG pode ser decodificado para RGBA e convertido para I420. A imagem passa pela thread de efeitos antes de alimentar a track de vídeo. | [`camera.rs`](../../rusty-teams-main/crates/calling/src/camera.rs#L568), [`video_send.rs`](../../rusty-teams-main/crates/calling/src/video_send.rs) |
| Compartilhamento de tela | `DesktopCapturer` da fork WebRTC enumera/captura fontes ou usa picker de sistema/portal. Os frames BGRA são convertidos para I420 antes de irem à track. | [`screen.rs`](../../rusty-teams-main/crates/calling/src/screen.rs#L198) |
| Áudio | O caminho normal tenta usar o ADM nativo do WebRTC. Há APM e um caminho de áudio em software para processamento/compartilhamento de som. | [`audio_io.rs`](../../rusty-teams-main/crates/calling/src/audio_io.rs), [`audio_switch.rs`](../../rusty-teams-main/crates/calling/src/call/audio_switch.rs) |
| Codificação/transporte | O encoder/transport é interno à fork WebRTC nativa. A fork inclui fábricas de encoders de plataforma conforme compilação; não achei escolha explícita do backend feita pelo app Rust. | [`video_encoder_factory.cpp`](../../rusty-teams-main/vendor/webrtc-sys/src/video_encoder_factory.cpp), [`webrtc-sys/build.rs`](../../rusty-teams-main/vendor/webrtc-sys/build.rs) |
| Recepção/decodificação | Tracks remotas são lidas por `NativeVideoStream`, limitadas por `FrameGate`, convertidas de I420 para BGRA e publicadas em `VideoHub`. O decoder fica dentro do motor WebRTC. | [`video_receive.rs`](../../rusty-teams-main/crates/calling/src/video_receive.rs), [`video_frame.rs`](../../rusty-teams-main/crates/calling/src/video_frame.rs) |
| Renderização | O manager armazena a última imagem por participante. A janela recebe evento apenas com chave/revisão e faz `fetch` do payload binário via `meeting-media://`. O React carrega pixels em WebGL ou usa conversão CPU/canvas 2D. | [`meeting_call.rs`](../../src-tauri/src/application/meeting_call.rs#L794), [`lib.rs`](../../src-tauri/src/lib.rs#L262), [`MeetingVideoTile.tsx`](../../src/features/meeting/MeetingVideoTile.tsx#L113) |
| Estado/controles | React envia comandos de controle por `invoke` e recebe estado/roster/captions/níveis por eventos Tauri; os frames não são serializados nesses eventos. | [`MeetingPrejoinWindow.tsx`](../../src/features/meeting/MeetingPrejoinWindow.tsx), [`commands/meeting.rs`](../../src-tauri/src/commands/meeting.rs) |
| Encerramento | `leave` envia hangup e para o engine; o manager limpa a geração e os frames associados. Preview tem ciclo separado e comandos explícitos de stop. | [`meeting_call.rs`](../../src-tauri/src/application/meeting_call.rs#L1044) |

## Inventário de APIs multimídia no WebView

| API/tecnologia | Uso encontrado | Classificação |
|---|---|---|
| `RTCPeerConnection`, `MediaStreamTrack` | Tipos em `video-performance.ts`; não encontrei import/uso da classe no restante do app. | Código órfão aparente, não é o transporte real da reunião. |
| `getUserMedia`, `MediaStream`, `AudioContext`, `setSinkId` | Teste de microfone/alto-falante de quatro segundos no pré-ingresso. Mede nível com analyser e toca tom de 440 Hz. | Uso real no WebView, mas fora do motor da chamada. |
| `MediaDevices.devicechange` | A tela de pré-ingresso observa mudança de dispositivos; a lista e a seleção vêm dos comandos Tauri. | Sinal de atualização da UI, não captura de mídia. |
| Canvas/WebGL2 | Dois canvases por tile de reunião; WebGL faz upload de BGRA/I420 e aplica shader. Se indisponível, I420→RGBA é feito em loop JavaScript e escrito com `putImageData`. | Parte real do caminho de renderização de vídeo. |
| WebGPU, disponibilidade de `getUserMedia` e `RTCPeerConnection` | Apenas sondagem exibida em `PerformanceDiagnostics.tsx`. | Diagnóstico de recursos do WebView; não identifica backend usado pela chamada nem aceleração efetiva. |
| `MediaRecorder`, `AudioWorklet`, WebCodecs, `getDisplayMedia`, `<video>`/`<audio>` | Não encontrei uso no código React/TypeScript pesquisado. | Sem ocorrência encontrada. |
| Canvas fora da reunião | `MessageContentView.tsx` desenha um frame pausado de conteúdo/GIF. | Fora do motor de chamada. |

O evento Tauri não carrega o frame como JSON/Base64. Mesmo assim, a rota atual não é zero-copy: no caminho local, os planos I420 são copiados para um `Vec`; `frame()` clona o `Vec` para responder ao URI; o WebView cria `ArrayBuffer`/`Uint8Array` e faz upload de textura. No remoto, o código converte o frame recebido para BGRA em memória da CPU antes da cópia/transferência. O fallback 2D também faz conversão por pixel em JavaScript.

## Inventário das dependências multimídia

- `package.json`/`package-lock.json`: React, Tauri API/plugins, Vite, ícones e virtualização de lista; não encontrei pacote npm de WebRTC, áudio/vídeo ou peer connection.
- `src-tauri/Cargo.toml`: depende por path dos crates locais `calling`, `chatsvc`, `session` e das forks `libwebrtc`/`webrtc-sys`.
- `calling/Cargo.toml`: `libwebrtc = 0.3.51`, `webrtc-sys = 0.3.48`, `cpal`, `nokhwa` (`input-native`), `deep_filter`, `tract-onnx`, `ndarray`, `image`, `zune-jpeg` e `ort`. `ort` seleciona features por alvo (CoreML em macOS, DirectML em Windows, WebGPU em Linux x86_64, sem esse acelerador nos demais casos listados).
- `webrtc-sys/build.rs`: chama `webrtc_sys_build::download_webrtc()` e faz o build da camada C++/CXX local; define flags e frameworks por alvo. Em macOS lista AVFoundation, CoreAudio, VideoToolbox, CoreVideo, Metal, IOSurface e ScreenCaptureKit; no Linux x86_64 há flag de VA-API; no Windows a fork contém Media Foundation e código de captura/áudio específico.
- `src-tauri/Cargo.lock`: registra versões dos pacotes, mas path dependencies locais continuam fora do snapshot do Git enquanto `rusty-teams-main/` for ignorado.

Esses manifestos mostram o que está incluído na compilação, não o backend efetivamente ativo. O código do app não registra uma ficha runtime de capacidade/seleção por dispositivo.

## Evidência por sistema operacional

| Sistema | O código atual demonstra | Não demonstra nesta auditoria |
|---|---|---|
| macOS | Frameworks Apple linkados na fork do WebRTC; câmera aberta pela API genérica `nokhwa`; compartilhamento usa `DesktopCapturer` e picker delegado. | O app não conecta `CVPixelBuffer`/IOSurface diretamente da câmera até encoder e tile; não há escolha/telemetria que prove VideoToolbox; não encontrei renderer de vídeo em `NSView`/Metal. O caminho de áudio de sistema em `cfg(not(windows))` é `parec`, não uma implementação CoreAudio explícita. |
| Windows | Descoberta do endpoint padrão via MMDevice/COM; loopback por processo com fallback para loopback de endpoint; encoders Media Foundation estão disponíveis condicionalmente na fork. | Não encontrei no app uma política de capability probe para Windows Graphics Capture, texturas D3D, encoder/decoder efetivamente escolhido ou renderer de superfície nativa. |
| Linux | Picker Portal selecionado por variáveis de sessão; captura de tela por `DesktopCapturer`; loopback executa `parec` em `@DEFAULT_MONITOR@`; VA-API aparece como flag condicional da fork. | Não encontrei sondagem de portal via D-Bus, identificação do backend GNOME/KDE/wlroots, distinção runtime entre PipeWire nativo/Pulse compat/daemon Pulse/ALSA/JACK, DMA-BUF compartilhado nem confirmação de driver/codec ativo. |

“Não demonstra” significa ausência de evidência no caminho do app lido, não afirma que a biblioteca nativa subjacente seja incapaz de oferecer o recurso.

Esta seção audita o aplicativo existente, não define o suporte da Native Media Engine. As referências a `parec` descrevem o caminho legado encontrado no app. A engine Linux usa Wayland, Portal para captura consentida e PipeWire nativo para streams. Xorg/X11 e PulseAudio não fazem parte do suporte da engine.

## Achados prioritários

### A1 — Fontes essenciais de dependências locais estão ignoradas pelo Git — bloqueador

`src-tauri/Cargo.toml` referencia `calling`, `chatsvc`, `session`, `libwebrtc` e `webrtc-sys` por caminhos relativos dentro de `rusty-teams-main/`. A regra [`.gitignore`](../../.gitignore#L30) ignora a árvore inteira; `git ls-files` não lista esses crates. O Cargo.lock registra versões/árvore de pacotes, mas não inclui o conteúdo de dependências por `path`.

**Impacto:** não é possível reproduzir a build do app a partir apenas do checkout Git. Isso é uma limitação do baseline existente; não deve ser resolvido acoplando a nova engine a essas dependências. A engine nova precisa ter workspace e dependências próprios, rastreáveis. A auditoria não alterou fontes nem forçou arquivos ignorados ao Git.

### A2 — Renderizador de vídeo ainda é parte do WebView — alto

Captura, transporte e decodificação acontecem nativamente, mas o renderizador do tile não. O caminho remoto converte para BGRA na CPU; o transporte ao WebView é uma resposta binária por URI customizado; React faz upload de textura ou conversão por pixel. O preview usa esquema semelhante, com planos I420. Isso contradiz o objetivo de renderização nativa integrada e é o gargalo arquitetural mais claro para reduzir cópias.

Não há evidência de `NSView`/`IOSurface`/`MTLTexture`, `HWND`/textura D3D ou surface Linux conectado aos tiles. O `raw-window-handle` encontrado em `src-tauri/src/lib.rs` é usado para arredondar a janela macOS, não para renderizar mídia.

### A3 — A política de capacidades é parcial e espalhada — alto

O picker de compartilhamento escolhe macOS por `cfg!(target_os)` e Linux por `WAYLAND_DISPLAY`/`XDG_SESSION_TYPE`. Não encontrei detector unificado que interrogue portal/D-Bus, backend PipeWire real, servidor de áudio, compositor, GPU/driver, permissão e suporte efetivo.

A fork `webrtc-sys` expõe lista/enum de encoders e inclui implementações condicionais de VideoToolbox, Media Foundation e VA-API. Porém não encontrei chamadas do aplicativo a `video_encoder_backend_list()` ou `set_video_encoder_backend()`, nem telemetry que comprove qual encoder acabou ativo. A presença de framework/linker flag não comprova aceleração em runtime.

### A4 — A captura/áudio do sistema não têm uma estratégia multiplataforma uniforme — alto

Para screen share, o código delega a captura ao `DesktopCapturer` da fork WebRTC e converte BGRA→I420. O seletor usa heurísticas de ambiente em vez de testar diretamente as capacidades e a disponibilidade do portal.

Para loopback de áudio, Windows tenta captura WASAPI por processo e cai para o endpoint inteiro. Em `cfg(not(windows))`, o caminho executa o processo externo `parec` com `@DEFAULT_MONITOR@`; isso é dependente do ecossistema PulseAudio e não representa integração nativa explícita com PipeWire, CoreAudio ou API de captura do sistema no macOS. É um ponto que requer prova de conceito e validação por OS antes de preservar/alterar.

### A5 — O teste de áudio do pré-ingresso ainda usa APIs do navegador — médio

`PrejoinScreen.tsx` abre stream com `getUserMedia`, calcula RMS no `requestAnimationFrame` e toca oscilador via `AudioContext`. É curto e não é o audio track da reunião, mas mantém prompts/permissões e comportamento de dispositivo no WebView; para cumprir “React só apresentação”, deve ser movido para comandos Rust.

### A6 — Compatibilidade Teams depende de contrato privado, não apenas de Graph — bloqueador de substituição do transporte

O motor usa Graph para `/me`, mas a negociação usa `api-emea.flightproxy.teams.microsoft.com/api/v2/epconv`, links Flightproxy `/api/v2/ep`, Trouter callbacks, tipo SDP `application/sdp-ngc-1.0`, grants TURN e formatos específicos da conversa/roster. Isso está em código e testes unitários de payload; não é uma API pública Graph de chamadas.

**Impacto:** trocar o transporte RTC ou mudar SDP/sinalização sem uma prova de interoperabilidade pode quebrar ingresso, renegociação, roster, compartilhamento e grupos. Preservar esses contratos é pré-requisito para qualquer substituição.

### A7 — Performance não pode ser concluída por leitura estática — aberto

Há controle de FPS/frames, coalescência em `VideoHub`, limites de tiles e threads de captura, mas não há baseline comparável nem medição por plataforma anexada a esta auditoria. `PerformanceDiagnostics` informa disponibilidade de APIs do WebView, não CPU/GPU/latência do backend real. Não há base para afirmar “mais rápido”, “zero-copy” ou “hardware ativo”.

## Capacidades que já existem e devem ser preservadas

- Ingresso em reunião por link/dados e consulta inicial de roster.
- Controles de microfone, câmera, seleção de dispositivo e atualização por hotplug.
- Preview de câmera e efeitos/plano de fundo no pré-ingresso.
- Câmera/screen share, roster e seleção de até três vídeos remotos solicitados como tiles pequenos.
- Reações, mão levantada, captions, gravação/consentimento, chat da reunião, convite e encerramento/saída.
- ICE/TURN, renegociação, caminhos de peer connection, callbacks Teams e tratamento de estados/reconexão.

Essas funções estão espalhadas pelo actor `call/mod.rs`, `signaling.rs`, `video_receive.rs`, `video_send.rs` e `MeetingCallManager`; não devem ser removidas como “legado de WebView”.

## Próximos passos da auditoria

1. Manter esta auditoria como baseline do app atual, sem transformar `src-tauri` em destino da primeira implementação.
2. Definir em documentos a fronteira de um workspace `crates/native-media-engine/` independente de Tauri, React, Graph e dos crates locais antigos.
3. Definir contratos de mídia, recursos GPU, capacidades e transportes antes de selecionar dependências concretas.
4. Planejar um `media-engine-lab` independente para experimentar captura, áudio, codecs, GPU e render nativos em macOS.
5. Documentar backends e testes Linux/Windows desde a arquitetura, mesmo que o primeiro hardware disponível para validação manual seja Mac.
6. Deixar sinalização Teams e integração com as chamadas do app para uma fase posterior, depois de a engine independente ter critérios de saída e medições próprias.

