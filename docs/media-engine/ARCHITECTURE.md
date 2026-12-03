# Arquitetura alvo — engine standalone

**Status:** arquitetura alvo em implementação. Existe um workspace independente inicial em `native-media-engine/`; os nomes abaixo continuam conceituais e serão ajustados conforme os adapters nativos ganharem fronteiras reais.

## Estado implementado até aqui

- Workspace Cargo standalone com `media-core`, `media-engine-lab` e pacote de testes externo.
- Tipos de evidência, lifecycle de sessão, seleção de backend e contadores distintos de import/blit/copy/readback.
- Adapter macOS usa Metal `Device::all()` para listar GPUs e AVFoundation `AVCaptureDeviceDiscoverySession` para enumerar câmeras sem pedir permissão. `discover_cameras()` e o relatório de capabilities também enumeram, sem iniciar captura, dimensões, pixel format fourcc e faixas de FPS anunciadas por cada `AVCaptureDeviceFormat`. Neste Mac, a webcam C920 apresentou 33 modos e a câmera integrada 7 modos; a captura física opt-in selecionou `640×480 420v`, verificou o CVPixelBuffer entregue e restaurou `1920×1080 420v`; os demais modos anunciados não foram testados via stream. `MacCameraCapture` exige autorização preexistente e configura `AVCaptureSession` em thread dedicada. `start_with_unique_id_and_format` escolhe modo por dimensões + media subtype FOURCC, sem fallback; no macOS, mantém o lock de configuração durante a captura para impedir que a sessão troque o modo. Um lease restaura o formato anterior em `stop` e também no cleanup de falha. Os pixel buffers nativos são validados e entregues por `VideoFrameQueue`; o encerramento para a sessão, desanexa o delegate e aguarda a fila serial de callbacks.
- Adapter Linux executa probes sem abrir mídia: conexão Wayland e inventário de protocolos, conexão X11 e extensões XWAYLAND/Composite/DAMAGE/MIT-SHM/RANDR/XFIXES, proprietário D-Bus do Portal/versão ScreenCast, identificação de GNOME/KDE por owner D-Bus e anúncio wlroots por protocolo, registro PipeWire com timeout, identidade do servidor Pulse com `NOAUTOSPAWN`, enumeração de placas ALSA, conexão JACK sem iniciar servidor, inventário V4L2 com falha de leitura de `/dev` separada de lista vazia e inventário Vulkan com tipo, versão da API, versão bruta do driver e extensões de device anunciadas. Extensões externas para FD/DMA-BUF/DRM modifier são evidência de anúncio; não provam importação nem suporte de formato/modifier.
- O adapter V4L2 abre câmeras single-planar com suporte a streaming, prioriza o formato raw atual ou negocia NV12/P010/YUYV/GREY, recebe buffers por MMAP e copia frames para armazenamento CPU limitado pela `VideoFrameQueue`. Métricas contabilizam bytes copiados, timestamps monotônicos do driver/fallback, rejeições e descartes. Multi-planar e importação DMA-BUF para GPU ainda não fazem parte desse caminho.
- Os testes ficam em `native-media-engine/tests/`, fora do código de produção. Os modelos/funções puras Linux rodam no Mac; a integração do adapter Linux foi executada em container Linux arm64 headless. Os contratos de compositor verificam owners GNOME/KDE, protocolos wlroots e ausência de prova; o inventário X11 distingue extensão presente/ausente/erro, e o V4L2 diferencia ausência de câmeras, erro ao ler `/dev` e varredura ainda não executada.
- O core de frames valida formatos, bit depth, planos, stride, geometria, bounds CPU e retenção de superfícies nativas. Wrappers de recursos implementam `Send + Sync` e são retidos por `Arc`, para que frames possam circular por workers; adapters devem encapsular operações que precisem voltar à fila proprietária do recurso. Os contratos comuns passaram nos testes macOS e Linux arm64 headless.
- O core inclui uma fila MPMC de capacidade fixa para frames, com política de manter os mais recentes. `push_latest` não bloqueia à espera de um consumidor, retorna o frame substituído ao adapter e conta frames aceitos e descartados; sob contenção, operações atômicas podem repetir. A captura Mac usa um canal limitado e uma thread de controle para liberar recursos descartados fora do callback; registra quando esse canal satura.
- Inventários continuam sem solicitar permissão nem abrir streams. A captura de câmera Mac exige autorização; `request_camera_access()` solicita a permissão nativa de forma assíncrona quando o estado está indeterminado. Neste Mac o status já era `authorized`, portanto não apareceu novo diálogo. `MacMetalFrameImporter` cria texturas Metal para frames `CVPixelBuffer` de câmera, ScreenCaptureKit e VideoToolbox; aceita BGRA8, NV12 e P010 e mantém cada `CVMetalTexture` retida durante o uso GPU. `MacMetalVideoProcessor` compila compute NV12→BGRA, P010→BGRA8 e YUYV→BGRA8, com matrizes BT.601/709/2020 e range full/limited. A conversão P010 genérica preserva os valores codificados; `submit_imported_p010_to_sdr_bgra_with_colorimetry` aceita attachments explícitos BT.2020/PQ/HLG e executa linearização, conversão de primaries, shoulder e codificação sRGB no Metal. O adapter lê matrix, primárias e transfer dos attachments Core Video, usa o fourcc para identificar range e conta os fallbacks BT.709/limited quando faltam tags; limita a três os frames em voo. O teste externo `tests/macos/p010_metal_compute.rs` passou neste Mac com entradas P010 sintéticas full/limited e readback diagnóstico de 8 bytes; isso valida o shader de matriz/range; `tests/macos/p010_core_video_import.rs` também alocou fixtures via CoreVideo/IOSurface, importou os planos R16/RG16 e executou compute Metal. O teste `tests/macos/p010_videotoolbox_roundtrip.rs` confirmou output P010 do decoder VideoToolbox neste Mac; câmera P010/HDR física e validação em display HDR continuam pendentes; o teste sintético PQ/HLG está em `tests/macos/color_metadata.rs`. `camera-capture --metal-process` processou 47 frames 1920×1080 em textura privada no GPU; o teste externo confirmou a recusa do quarto frame simultâneo. `camera-preview` anexa `CAMetalLayer` à view AppKit do lab e apresenta diretamente o resultado de compute no drawable; uma execução real de 10 segundos apresentou 271 frames de 273 callbacks, sem backpressure. `MacVideoEncoder` cria sessões VideoToolbox H.264/HEVC para frames `CVPixelBuffer`, aplica política de aceleração hardware/software, consulta `UsingHardwareAcceleratedVideoEncoder` e copia cada access unit para uma fila limitada com métricas de bytes. `MacVideoDecoder` reconstrói o format description a partir dos SPS/PPS ou VPS/SPS/PPS, cria samples CoreMedia e devolve frames `CVPixelBuffer` nativos em fila limitada; o teste físico câmera→H.264/HEVC Main→VideoToolbox decode→Metal passou com 24 frames consecutivos por codec, hardware confirmado nos dois caminhos, sem perdas ou erros e com importação de frames decodificados em texturas Metal. O bitstream é copiado entre CoreMedia e a fila Rust, então esse trecho ainda não é zero-copy. A prova é específica deste dispositivo, não é benchmark nem prova de zero-copy do driver. A escala de aspecto/letterbox usa o mesmo compute shader. `metal-self-test` usa compute sintético e readback diagnóstico de 8 bytes; não mede desempenho. A CLI de captura de tela e o teste físico opt-in agora processam frames ScreenCaptureKit com compute Metal: 56 frames NV12 1512×982 em 2 s até texturas BGRA privadas, sem readback, backpressure ou frames em voo no encerramento. O callback classifica os attachments SCFrameStatus e separa amostras sem conteúdo de rejeições reais. A captura P010/HDR física e a apresentação em display HDR continuam pendentes. Resize, fullscreen, minimização/restauração, HiDPI 2×, oclusão e preview de 15 min passaram no Mac; troca de monitor, reprodução contínua, renegociação de formato e benchmark abrangente seguem pendentes.
- O adapter CoreAudio enumera entradas/saídas e lê o estado TCC sem prompt. `request_microphone_access()` solicita autorização explicitamente por `AVAudioApplication` em macOS 14+ e por AVFoundation em versões anteriores; `MacAudioCapture::start` não pede permissão. A captura usa HAL Output Audio Unit em F32 intercalado, com pool pré-alocado e fila limitada. Após autorização TCC concedida pelo usuário em 02/12/2026, o teste físico opt-in de microfone entregou um bloco F32 e encerrou sem erro; a captura histórica de 187 blocos em 2 s a 48 kHz mono permanece evidência separada. `MacAudioPlayback` envia F32 intercalado ao dispositivo de saída pela HAL Output Audio Unit, na taxa/canais nativos, usando pool pré-alocado e fila limitada. O callback copia amostras, zera o trecho em underrun e atualiza contadores atômicos; não aloca, bloqueia nem registra logs. `stop()` fecha atomicamente a entrada de produtores, espera operações de submissão em andamento, para e descarta o Audio Unit e só então drena buffers. O teste físico submeteu um tom de 440 Hz, amplitude 0,03, por cerca de 250 ms e confirmou callbacks, frames da fila e stop idempotente; não mediu a saída acústica. O comando manual `audio-playback` gera tom audível e não é executado pela suíte. `MacSystemAudioCapture` usa o CoreAudio global process tap, um aggregate input privado e um IOProc CoreAudio direto com pool/fila limitados; exige macOS 14.2 ou posterior e pode acionar o consentimento TCC apenas quando `start()` é chamado. O tap mantém o áudio do dispositivo sem mute; o teste físico externo permanece ignorado por padrão, mas passou neste Mac após consentimento TCC: capturou o tom reproduzido e encerrou corretamente. A captura direta ScreenCaptureKit lista displays/janelas após preflight TCC e inicia por índice/`window_id`, retendo os `CVPixelBuffer` nativos em fila limitada. O lab também oferece `screen-capture --pick`: no macOS 14+, o `SCContentSharingPicker` permite ao usuário selecionar display, app ou janela e então cria a stream a partir do filtro entregue pelo sistema. Inventário não abre picker nem pede permissão; a rota direta exige TCC já autorizado. Nenhuma rota de tela inclui áudio; captura de áudio do sistema permanece separada em CoreAudio. O áudio de sistema é capturado separadamente pelo adapter CoreAudio. Captura e compute ScreenCaptureKit também foram exercitados neste Mac; os testes de hardware continuam ignorados por padrão. Linux mantém captura V4L2 single-planar via MMAP e captura PipeWire Video/Source; o último caminho copia NV12/P010/packed mapeados para frames CPU numa fila limitada. A fonte NV12 GStreamer foi validada em runtime na VM; DMA-BUF ainda não é importado. Ainda faltam AEC, conversão de taxa/canais, hotplug, latência, playout contínuo de codec, DMA-BUF e integração do compositor à janela/tiles da aplicação. O compositor Metal aceita até nove fontes NV12/P010/YUYV e escreve cada tile por compute diretamente numa textura BGRA privada de no máximo 256 MiB, sem superfície intermediária ou blit. Testes sintéticos NV12/P010/YUYV passaram; integrações físicas compuseram dois CVPixelBuffers NV12 e dois YUYV em textura privada. O decoder VideoToolbox já produziu P010 neste Mac; uma câmera P010 ainda falta. Isso não valida fontes simultâneas independentes, layout de reunião, mudança de monitor nem desempenho. O preview validou resize e HiDPI 2×, sem uma segunda tela disponível. O foco ativo atual é macOS, conforme D-019; os resultados Linux já obtidos permanecem registrados separadamente.
- O core Linux planeja a rota de captura por sessão: Wayland/XWayland exigem Portal; X11 prefere Portal e só seleciona Composite/MIT-SHM ou readback CPU depois de comprovar que o Portal não está disponível antes do consentimento. Cancelamento, negação, revogação, falha de FD e stream inválido não contornam o picker. O adapter Linux já abre a sessão ScreenCast via XDG Portal, conecta o FD remoto PipeWire e recebe buffers por um intervalo limitado. Ele contabiliza frames/bytes/dimensões/formato e tipos `spa_data`; copia frames packed já mapeados para uma fila CPU limitada, sem solicitar mmap. O callback de tela ainda não copia NV12/P010. Uma interrupção depois do stream ativo dispara no máximo uma nova sessão Portal, com consentimento do sistema; erros antes do primeiro frame não entram em retry. Import GPU, modifier/fences, render e captura direta X11 continuam pendentes. O fluxo real do picker/recovery ainda não foi executado em uma sessão Linux gráfica.

## Objetivo e fronteira

Construir primeiro um motor multimídia Rust-first, nativo por sistema operacional e GPU-first para vídeo. A engine vive dentro do repositório, mas como workspace Cargo independente. Ela deve compilar, executar, diagnosticar dispositivos e testar fluxos locais sem carregar o app Tauri/React.

Não fazem parte do primeiro produto standalone: login Graph, mensageria, notificações, webhooks, calendário, signaling Teams e UI de chamada do app. A engine fornece contratos para RTC e será conectada a essas peças em uma fase posterior.

## Vista de componentes

```mermaid
flowchart TB
  Lab[media-engine-lab / CLI] --> API[Engine API]
  API --> Core[media-core: formatos, relógio, recursos, erros]
  API --> Caps[capability service]
  API --> Session[session and graph orchestration]
  Session --> Capture[capture backends]
  Session --> Audio[audio engine]
  Session --> Codec[codec engine]
  Session --> Effects[effects engine]
  Session --> RTC[RTC transport contract]
  Session --> Render[native compositor]
  Capture --> Platform[macOS / Windows / Linux adapters]
  Audio --> Platform
  Codec --> Platform
  Effects --> Platform
  Render --> Platform
  Platform --> Hardware[OS APIs, drivers, GPU and devices]
  Telemetry[media-telemetry] --- Session
  Telemetry --- Platform
```

`media-engine-lab` é o primeiro host da engine e não é o app SuperiorTeams. Hoje expõe inspeção de capacidades, captura de câmera, microfone, display e uma janela de prévia nativa da câmera no macOS, além de fluxos Linux existentes. O host combina comandos CLI com uma janela AppKit/Metal e não depende da WebView.

## Workspace conceitual

```text
native-media-engine/                 # workspace Cargo independente
  crates/
    media-core/                      # contratos, formatos, tempo, recursos e erros
    media-capabilities/              # descoberta e relatório runtime
    media-engine/                    # lifecycle, sessões e orquestração
    media-audio/                     # captura, reprodução e processamento
    media-video/                     # tracks e política de frames
    media-capture/                   # contratos de câmera/tela
    media-codecs/                    # encode/decode e consulta de suporte
    media-effects/                   # filtros e processamento de imagem
    media-compositor/                # layout e composição nativa
    media-platform-macos/             # AVFoundation, CoreAudio, Metal...
    media-platform-windows/           # MF, WASAPI, D3D, WGC...
    media-platform-linux/             # PipeWire, V4L2, portal, Vulkan...
    media-rtc/                        # contratos e adaptadores substituíveis
    media-telemetry/                  # cópias, GPU, latência e diagnósticos
    media-engine-lab/                 # executável de teste independente
```

Nem todo item precisa virar crate: durante a implementação, consolidar módulos pequenos se isso mantiver separação clara sem impor overhead de manutenção. Os crates `media-platform-*` são compilados somente nos alvos correspondentes; tipos comuns permanecem sem dependência de API de janela.

## Separação de responsabilidades

- **Rust core:** lifecycle, sessões, fila/backpressure, relógio A/V, formato, seleção de backend, ownership, telemetria e fallback.
- **Backends nativos:** acesso aos dispositivos, GPU, codecs e recursos de sistema operacional via bindings consolidados.
- **Harness standalone:** inicia e para recursos, apresenta preview, lista capacidades e coleta relatórios reproduzíveis.
- **RTC transport:** contrato para enviar/receber mídia codificada e reportar estado; a engine não presume Teams ou Graph.
- **Aplicação futura:** mantém autenticação, sinalização específica do Teams, estado de reunião, layout/interações e notificações. Conversa com a engine por API de controle quando a engine estiver validada.

O core não depende de Tauri, React, WebView, `src-tauri`, stores frontend, `session`, `chatsvc` nem endpoints privados Teams. A futura ponte Tauri será um adaptador host fora do core.

## Planos de dados

### Vídeo de saída

```mermaid
flowchart LR
  Capture[Native capture] --> Import[Import/retain native surface]
  Import --> Effects[GPU effects and color operations]
  Effects --> Preview[Native preview/compositor]
  Effects --> Encode[Hardware encoder when compatible]
  Encode --> RTC[RTC transport: encoded packets/frames]
```

Preview e encoder devem consumir o mesmo frame nativo referenciado, sempre que formato, sincronização e API permitirem. Se for necessário blit/conversão, contabilizar como GPU copy; se houver readback à CPU, registrar como CPU readback.

### Vídeo recebido

```mermaid
flowchart LR
  RTC[RTC transport] --> Jitter[jitter/depacketization]
  Jitter --> Decode[Hardware decoder when compatible]
  Decode --> Frame[Native frame resource]
  Frame --> Compose[Native GPU compositor]
  Compose --> Surface[Native preview surface]
```

O primeiro harness pode usar um gerador sintético/loopback local sem Teams para verificar o pipeline inteiro. Uma futura integração de chamadas fornecerá signaling e streams por contrato; pixels não atravessam JSON, eventos Tauri, Base64, canvas ou APIs de mídia do navegador.

## Tipos e ownership de frame

O frame comum implementado representa sequência, timestamp monotônico, dimensões, formato, plano/stride, colorimetria, bit depth e armazenamento. A validação cobre BGRA/RGBA, RGBA16F, NV12/P010, YUYV e Gray8, incluindo profundidade, número de planos, stride, linhas, sobreposição, overflow e tamanho do allocation CPU. Cada plano pode indicar offset na mesma alocação ou declarar endereço separado; offsets contíguos são obrigatórios para frames CPU e não são inventados para superfícies nativas. O armazenamento nativo é uma referência dona do recurso, não um inteiro cru nem um `Vec<u8>` universal. Os tipos disponíveis identificam CVPixelBuffer, IOSurface, D3D11, DXGI, DMA-BUF, EGLImage, Vulkan e outros recursos nativos.

O contrato já cobre lifetime, clonagem de referência, identidade do device e liberação determinística. Os wrappers precisam ser `Send + Sync`; adapters não podem expor handles cujo acesso concorrente seja inseguro e devem encaminhar operações thread-affine para a fila proprietária. A fila de frame é limitada e substitui o mais antigo sob backpressure, sem bloquear o produtor. Fence acquire/release, planos/modifiers DRM e operações reais de import/export ainda precisam ser adicionados junto aos pipelines nativos. O contrato não comprova zero-copy nem compatibilidade de qualquer recurso com GPU.

## Áudio

Áudio é CPU-first e realtime: callbacks com buffer pré-alocado, fila limitada e sem I/O, logging, alocação ou mutex bloqueante no callback. No macOS, a captura de entrada usa HAL Output Audio Unit e `AudioUnitRender`, preserva a taxa/canais do dispositivo e entrega F32 intercalado em blocos com sequência e timestamp host monotônico convertido para nanossegundos. O pool tem tamanho e limite de frames configuráveis; starvation, overflow, falha de render e fallback de timestamp são contabilizados. O consumidor precisa liberar cada bloco para reciclar o buffer; `stop` descarta primeiro o Audio Unit e só depois libera o contexto do callback. O caminho de microfone não pede permissão e retorna erro se TCC ainda não estiver autorizado. A saída também usa HAL Output Audio Unit: o produtor preenche buffers F32 intercalados pré-alocados, submete-os a uma fila limitada e o callback copia os frames ao buffer CoreAudio. Se faltar dado, o restante sai zerado; tamanho máximo, backpressure, underrun, callback concorrente e layout inválido são observáveis em métricas. O fechamento por gate atômico impede que `stop()` drene a fila antes de terminar uma submissão concorrente; o callback não espera o produtor nem adquire mutex. O sink não converte taxa/canais e não é ainda um player integrado ao decoder. `MacSystemAudioCapture` cria um CoreAudio process tap global, unmuted e privado, inclui-o em aggregate device e usa um IOProc CoreAudio direto para entregar blocos F32 pela fila limitada. Requer macOS 14.2+, declara `NSAudioCaptureUsageDescription` no lab e inicia o consentimento TCC somente na chamada explícita de `start()`; após o usuário conceder a permissão, o teste físico capturou o tom de playback e parou corretamente neste Mac. AEC com referência alinhada, resampling, VAD, denoise, AGC, hotplug, playout contínuo e medição de latência continuam pendentes. GPU não é requisito do caminho de áudio.

## Relógios de captura macOS

AVFoundation fornece os PTS da câmera no timebase de `AVCaptureSession.synchronizationClock`; ScreenCaptureKit fornece os PTS no clock de `SCStream.synchronizationClock`. O adapter converte ambos com `CMSyncConvertTime` para o host clock de CoreMedia, que corresponde à base host usada por `AudioTimeStamp.mHostTime` no CoreAudio. O clock da sessão AVFoundation só é consultado após o início da captura. Cada adapter contabiliza conversões que não puderam ser feitas e usa o instante atual do host como fallback observável; esse fallback não deve ser confundido com o timestamp de captura da amostra.

A integração física `tests/macos/media_clock_synchronization.rs` confirmou câmera e microfone no mesmo domínio temporal, com diferença observada de 70,8 ms e zero fallbacks; `tests/macos/screen_capture_lifecycle.rs` confirmou o clock ScreenCaptureKit, frames recebidos, zero fallbacks e encerramento limpo ([evidência](evidence/macos/media-clock-synchronization/2026-12-02/run-01.json)). Isso valida a normalização do domínio do relógio neste Mac, não drift/jitter de longa duração, latência captura→saída, nem sincronização contínua de playout. Esses cenários continuam como gates separados.

## Captura de tela macOS

O adapter usa ScreenCaptureKit para consultar displays compartilháveis e iniciar uma `SCStream` filtrada para um display por índice. O callback preserva o `CVPixelBuffer` do `CMSampleBuffer`; frames são validados e publicados em fila limitada, e recursos descartados seguem para uma thread de liberação. `SCStreamConfiguration` limita a fila nativa a três buffers, usa dimensão em pixels do display e entrega NV12. Esta stream não inclui áudio; a captura de áudio de sistema está separada em `MacSystemAudioCapture` via CoreAudio process tap. A seleção direta por índice/ID continua disponível; o lab oferece a seleção nativa `SCContentSharingPicker` por `--pick` no macOS 14+. O adapter também expõe `present_application()` para abrir o picker no estilo de seleção de aplicativo e restringe os modos permitidos a `SingleApplication`; `tests/macos/screen_content_picker.rs` tem um caso opt-in que exige que o alvo retornado seja um aplicativo. Os testes físicos selecionaram a janela host (NV12 560×152) e o display inteiro (NV12 1512×982, display_id 1), validaram o primeiro frame e encerraram a stream. A seleção de aplicativo passou no teste físico: o picker abriu em `SingleApplication` e o ScreenCaptureKit retornou um filtro de estilo `Display` com exatamente um app incluído e nenhuma janela avulsa. O adapter classifica pelo escopo efetivo, capturou um frame NV12 3024×1964 de `Code` (`com.microsoft.VSCode`) e encerrou sem erro ([evidência](evidence/macos/screen-picker-application/2026-12-02/run-03.json)). O preflight TCC é somente leitura; `start_display` exige permissão já concedida. Inventário e limites de configuração têm testes padrão no Mac; os testes que iniciam captura real ficam ignorados. O teste físico opt-in também confirmou frames NV12 completos, importação das duas texturas e compute em textura BGRA privada.

## Estratégia de fallback

Cada recurso escolhe seu backend por runtime e combinação de formato/dispositivo. O caminho comum é nativo acelerado se realmente inicializar e passar uma verificação curta. Fallbacks permanecem funcionais: hardware incompatível → backend nativo alternativo → software CPU → desabilitado com motivo acionável. O relatório mostra o caminho que está ativo, não só o que foi compilado.

## Entregáveis standalone

1. `media-engine-lab` lista capacidades e dispositivos sem entrar em chamada.
2. Preview local de câmera e áudio com controles de start/stop e seleção.
3. Teste de captura/preview de tela com consentimento do sistema.
4. Testes de encode/decode loopback local para formatos habilitados.
5. Relatório que evidencia backend, aceleração real, cópias/readbacks e latências.

Somente depois desses fluxos serem independentes e repetíveis será desenhado o adapter de integração ao app e à sinalização Teams.
