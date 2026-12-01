# Arquitetura alvo — engine standalone

**Status:** arquitetura alvo em implementação. Existe um workspace independente inicial em `native-media-engine/`; os nomes abaixo continuam conceituais e serão ajustados conforme os adapters nativos ganharem fronteiras reais.

## Estado implementado até aqui

- Workspace Cargo standalone com `media-core`, `media-engine-lab` e pacote de testes externo.
- Tipos de evidência, lifecycle de sessão, seleção de backend e contadores distintos de import/blit/copy/readback.
- Adapter macOS usa Metal `Device::all()` para listar GPUs e AVFoundation `AVCaptureDeviceDiscoverySession` para enumerar câmeras sem pedir permissão. `MacCameraCapture` exige autorização preexistente, configura `AVCaptureSession` em thread dedicada, recebe pixel buffers no formato nativo, valida metadados e os entrega por `VideoFrameQueue`; o encerramento para a sessão, desanexa o delegate e aguarda a fila serial de callbacks.
- Adapter Linux executa probes sem abrir mídia: conexão Wayland e inventário de protocolos, conexão X11 e extensões XWAYLAND/Composite/DAMAGE/MIT-SHM/RANDR/XFIXES, proprietário D-Bus do Portal/versão ScreenCast, identificação de GNOME/KDE por owner D-Bus e anúncio wlroots por protocolo, registro PipeWire com timeout, identidade do servidor Pulse com `NOAUTOSPAWN`, enumeração de placas ALSA, conexão JACK sem iniciar servidor, inventário V4L2 com falha de leitura de `/dev` separada de lista vazia e inventário Vulkan com tipo, versão da API, versão bruta do driver e extensões de device anunciadas. Extensões externas para FD/DMA-BUF/DRM modifier são evidência de anúncio; não provam importação nem suporte de formato/modifier.
- O adapter V4L2 abre câmeras single-planar com suporte a streaming, prioriza o formato raw atual ou negocia NV12/P010/YUYV/GREY, recebe buffers por MMAP e copia frames para armazenamento CPU limitado pela `VideoFrameQueue`. Métricas contabilizam bytes copiados, timestamps monotônicos do driver/fallback, rejeições e descartes. Multi-planar e importação DMA-BUF para GPU ainda não fazem parte desse caminho.
- Os testes ficam em `native-media-engine/test/`, fora do código de produção. Os modelos/funções puras Linux rodam no Mac; a integração do adapter Linux foi executada em container Linux arm64 headless. Os contratos de compositor verificam owners GNOME/KDE, protocolos wlroots e ausência de prova; o inventário X11 distingue extensão presente/ausente/erro, e o V4L2 diferencia ausência de câmeras, erro ao ler `/dev` e varredura ainda não executada.
- O core de frames valida formatos, bit depth, planos, stride, geometria, bounds CPU e retenção de superfícies nativas. Wrappers de recursos implementam `Send + Sync` e são retidos por `Arc`, para que frames possam circular por workers; adapters devem encapsular operações que precisem voltar à fila proprietária do recurso. Os contratos comuns passaram nos testes macOS e Linux arm64 headless.
- O core inclui uma fila MPMC de capacidade fixa para frames, com política de manter os mais recentes. `push_latest` não bloqueia à espera de um consumidor, retorna o frame substituído ao adapter e conta frames aceitos e descartados; sob contenção, operações atômicas podem repetir. A captura Mac usa um canal limitado e uma thread de controle para liberar recursos descartados fora do callback; registra quando esse canal satura.
- Inventários continuam sem solicitar permissão nem abrir streams. A captura de câmera Mac é um fluxo real isolado e exige autorização; `request_camera_access()` solicita a permissão nativa de forma assíncrona quando o estado está indeterminado. Neste Mac o status já era `authorized`, portanto não apareceu novo diálogo. `MacMetalFrameImporter` cria texturas Metal para os planos suportados dos `CVPixelBuffer`; captura + importação foram executadas com frames NV12 1920×1080. Linux tem captura V4L2 single-planar via MMAP, com cópia CPU contada; a integração ainda depende de câmera física em host Linux. Ainda faltam captura Mac via ScreenCaptureKit, áudio, codecs, DMA-BUF, comandos/shaders Metal, renderer e adapter Windows.
- O core Linux planeja a rota de captura por sessão: Wayland/XWayland exigem Portal; X11 prefere Portal e só seleciona Composite/MIT-SHM ou readback CPU depois de comprovar que o Portal não está disponível antes do consentimento. Cancelamento, negação, revogação, falha de FD e stream inválido não contornam o picker. O adapter Linux já abre a sessão ScreenCast via XDG Portal, conecta o FD remoto PipeWire e recebe metadados dos buffers por um intervalo limitado. Ele contabiliza frames/bytes/dimensões/formato e tipos `spa_data` observados, não solicita mmap e devolve os buffers sem reter pixels. Uma interrupção depois do stream ativo dispara no máximo uma nova sessão Portal, com consentimento do sistema; erros antes do primeiro frame não entram em retry. Import GPU, modifier/fences, render e captura direta X11 continuam pendentes. O fluxo real do picker/recovery ainda não foi executado em uma sessão Linux gráfica.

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

`media-engine-lab` é o primeiro host da engine e não é o app SuperiorTeams. Ele expõe inspeção de capacidades, captura de teste, áudio de loopback local, renderização nativa e estatísticas. A forma final do harness (CLI, janela de preview ou ambos) será escolhida sem dependência da WebView.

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

Áudio é CPU-first e realtime: callbacks com buffer pré-alocado, ring/SPSC quando apropriado, fila limitada e sem I/O, logging ou mutex bloqueante no callback. AEC utiliza sinal de referência de reprodução; resampling, VAD, denoise e AGC são módulos selecionáveis. GPU não é requisito do caminho de áudio.

## Estratégia de fallback

Cada recurso escolhe seu backend por runtime e combinação de formato/dispositivo. O caminho comum é nativo acelerado se realmente inicializar e passar uma verificação curta. Fallbacks permanecem funcionais: hardware incompatível → backend nativo alternativo → software CPU → desabilitado com motivo acionável. O relatório mostra o caminho que está ativo, não só o que foi compilado.

## Entregáveis standalone

1. `media-engine-lab` lista capacidades e dispositivos sem entrar em chamada.
2. Preview local de câmera e áudio com controles de start/stop e seleção.
3. Teste de captura/preview de tela com consentimento do sistema.
4. Testes de encode/decode loopback local para formatos habilitados.
5. Relatório que evidencia backend, aceleração real, cópias/readbacks e latências.

Somente depois desses fluxos serem independentes e repetíveis será desenhado o adapter de integração ao app e à sinalização Teams.
