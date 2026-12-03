# Native Media Engine — checklist de plataforma V2

**Foco atual:** macOS, conforme D-019.
**Escopo:** implementação, critérios de aceite e evidências da engine independente.
**Origem das evidências:** [checklist original](PLATFORM_CHECKLIST.md), preservado como registro histórico.

## Escopo da engine

A Native Media Engine é uma biblioteca Rust com workspace, API e laboratório próprios. Ela seleciona backends nativos para capturar, processar, codificar, decodificar, compor e reproduzir mídia. O laboratório exercita a API em modo headless e pode abrir um preview diagnóstico para validar a apresentação.

O Superior Teams é um possível consumidor futuro. O aplicativo e seus adapters são responsáveis pela UI, autenticação, sinalização, transporte de rede e ciclo de vida das chamadas. A engine tem build, documentação, testes e aceite próprios. Qualquer integração futura é uma entrega do host consumidor.

As referências são [arquitetura](ARCHITECTURE.md), [capacidades por plataforma](PLATFORM_CAPABILITIES.md), [matriz de testes](TEST_MATRIX.md), [limitações](KNOWN_LIMITATIONS.md), [baseline](PERFORMANCE_BASELINE.md) e [decisões](DECISIONS.md). Para incrementos Apple cobertos pela D-019, consultar a [referência GStreamer](GSTREAMER_MACOS_REFERENCE.md).

## Alvos e estágios de entrega

- **WIN:** Windows 11, com runtime, edição/arquitetura, driver, dispositivos e sessão registrados para cada execução.
- **MAC:** macOS, com versão, chip, dispositivos, permissões TCC e APIs efetivamente iniciadas registrados.
- **KDE PA:** KDE Plasma/KWin e daemon PulseAudio real. Se o servidor Pulse for `pipewire-pulse`, classificar como PipeWire e registrar a compatibilidade Pulse separadamente.
- **KDE PW:** KDE Plasma/KWin e conexão funcional ao grafo PipeWire. `pipewire-pulse` pode coexistir como compatibilidade sem mudar o perfil.
- **GNOME PA:** GNOME Shell/Mutter e daemon PulseAudio real, não `pipewire-pulse`.
- **GNOME PW:** GNOME Shell/Mutter e conexão funcional ao grafo PipeWire; registrar `pipewire-pulse` separadamente.

Os perfis de áudio não substituem a identificação de sessão gráfica. Em cada perfil Linux registrar também Wayland, X11/Xorg, XWayland/mista ou headless. Para captura de tela, o Portal/PipeWire pode ser uma dependência de vídeo mesmo quando o servidor de áudio selecionado é PulseAudio; os dois eixos são detectados separadamente.

| Estágio | Unidade de avaliação | Critério |
|---|---|---|
| **MVP standalone** | Um OS ou um perfil Linux, com a sessão gráfica suportada identificada | O conjunto mínimo da engine funciona no alvo e passa com evidência própria. |
| **Alpha e beta** | Cobertura acompanhada nos seis ambientes da matriz | Registrar o avanço, o hardening e as limitações por ambiente. Os limiares de cobertura de cada estágio precisam ser definidos antes da respectiva declaração. |
| **Release** | Mac, Windows e Linux | Declarar versões, arquiteturas e perfis Linux suportados. Para cada alvo publicado, validar o MVP, a regressão, a estabilidade e os limites de desempenho acordados. |

Identificar sempre o alvo ao reportar o MVP. Exemplos de escopo são **MVP Windows 11**, **MVP macOS Apple Silicon** e **MVP Linux KDE + PipeWire em Wayland**. O estado de cada alvo está no checklist correspondente.

## Chamadas pela rede e consumo da API

O funcionamento local da engine dispensa RTC. No mesmo processo, o laboratório pode alimentar o decoder com a saída do encoder, encaminhar frames ao compositor ou a um sink diagnóstico e passar PCM para reprodução local. Esses fluxos exercitam formatos, timestamps, filas e propriedade dos recursos pela API pública.

Um host Tauri pode consumir a engine diretamente no backend Rust. O backend cria `MediaEngine::for_host()`, mantém as sessões e expõe comandos, status e eventos à UI. Frames, PCM e superfícies podem permanecer no código nativo. Para mostrar vídeo numa janela, o host conecta uma superfície nativa e cuida do ciclo de vida dela. A [fachada Rust](../../native-media-engine/crates/media-engine/src/lib.rs) já expõe os serviços, com cobertura de backend indicada por alvo nesta matriz.

Para chamadas e reuniões pela rede, o Superior Teams usará a Native Media Engine junto com o crate externo `rtc`, uma implementação de WebRTC em Rust. O backend Tauri fará essa composição. A engine cuida de captura, processamento, codecs e reprodução. O crate fornece os protocolos WebRTC, incluindo ICE, DTLS e RTP/RTCP. O projeto delega esses protocolos ao crate e mantém a dependência de rede no host. [Documentação do crate rtc](https://docs.rs/rtc/latest/rtc/)

Como `rtc` é Sans-I/O, o adapter do host conecta o crate aos sockets, ao loop de eventos e aos timers. O aplicativo fornece o canal de sinalização para trocar ofertas, respostas e candidatos ICE e gerencia o ciclo de vida das chamadas e reuniões. O adapter também liga as saídas e entradas de mídia da engine às tracks do RTC. A integração e a interoperabilidade em chamadas reais são critérios do aplicativo. O MVP standalone continua sendo validado por OS ou perfil no laboratório da engine. [Sinalização e loop de eventos de rtc](https://docs.rs/rtc/latest/rtc/#core-api-methods)

## Estado executivo — MVP standalone macOS

**Em desenvolvimento.** O [checklist macOS](#macos-mac) detalha o estado de cada critério no alvo atual.

### Comprovado no Mac

- [x] Captura de câmera física em modos/FPS variados, troca entre dispositivos, desconexão USB e recuperação após reconexão. O teste de falha parcial restaurou o modo anterior.
- [x] Pipeline local com AVFoundation, Metal e encode/decode H.264 e HEVC acelerados por VideoToolbox neste host.
- [x] Captura de tela e janela com ScreenCaptureKit, importação Metal e captura dos displays que o sistema reportou como compartilháveis.
- [x] Pause/resume do mesmo stream ScreenCaptureKit, com interrupção dos frames completos durante a pausa, retomada e stop limpo. [Evidência](evidence/macos/screen-capture-pause-resume/2026-12-03/run-01.json)
- [x] Loopback acústico de microfone e playback. Ensaio de câmera + microfone com clocks medidos por 10 s. [Áudio](evidence/macos/audio-acoustic-loopback/2026-12-03/run-01.json) · [Clocks](evidence/macos/media-clock-synchronization/2026-12-03/run-01.json)
- [x] Captura simultânea de tela e áudio do sistema com playback em dois ciclos. O tap entregou 48 kHz estéreo, o playback negociou 44,1 kHz estéreo e o conversor processou 68 blocos por ciclo sem alocar. Houve dois callbacks silenciosos de partida por ciclo, sem overflow ou starvation. [Evidência](evidence/macos/screen-share-system-audio/2026-12-03/run-01.json)

### A fechar no mínimo macOS

- [ ] Validar estados TCC negado/revogado e recuperação de câmera, microfone e captura de tela no sistema real. Completar cleanup e retry dos adapters relevantes após falha parcial. `FND-002`, `FND-004`
- [ ] Fechar a evidência de áudio contínuo no perfil, com endpoints selecionados, formatos e clocks explícitos, troca ou recuperação de endpoint e limites de fila. `AUD-001..004`, `AUD-008`
- [ ] Validar fechamento de janela, perda da origem e hotplug de monitor. Exercitar o controle local do áudio do sistema na sessão de captura. `SHR-004..005`
- [ ] Registrar os fluxos completos pelo harness da engine, com repetição, recuperação e reabertura dos recursos. `QA-002`, `QA-005`, `QA-008`

As caixas marcadas registram provas específicas. Metadados adicionais de câmera, cobertura de dispositivos e baseline de hardening continuam acompanhados no catálogo.

## Estado executivo — MVP standalone Windows

**Em desenvolvimento.** A evidência registrada vem do Windows 11 Pro ARM64 em uma VM VMware. O [checklist Windows](#windows-11-win) detalha os critérios e a [matriz de testes](TEST_MATRIX.md) registra as execuções.

### Comprovado no Windows

- [x] Build e testes do workspace no alvo ARM64, com inventário de câmera e codecs via Media Foundation.
- [x] Encode e decode H.264 em software com frames sintéticos pelo Media Foundation Transform (MFT).
- [x] Sondagem e testes de contrato do Windows Graphics Capture (WGC). A validação de captura em uma sessão interativa segue pendente.

### A fechar no mínimo Windows

- [ ] Implementar captura de microfone e reprodução simultânea via WASAPI, com seleção de endpoint, formato, clocks, filas limitadas e recuperação. Validar loopback de áudio do sistema quando incluído no alvo. `AUD-001..004`, `AUD-008`
- [ ] Capturar câmera física via Media Foundation, executar o roundtrip local até a saída de frames e registrar o backend de codec efetivamente usado. Exercitar a troca de câmera e a recuperação aplicáveis. `CAM-001..003`, `VID-001..004`
- [ ] Validar captura de monitor e janela via WGC em sessão interativa, com consentimento, pausa, perda da origem e reabertura. Se o alvo incluir áudio do sistema, validar a sincronização com a captura. `SHR-001..005`
- [ ] Exercitar falhas parciais, liberação de recursos e os fluxos completos no laboratório standalone do alvo. `FND-002`, `FND-004`, `QA-002`, `QA-005`, `QA-008`

## Estado executivo — MVP standalone Linux

**Em desenvolvimento por perfil.** Cada combinação de desktop, sessão gráfica e servidor de áudio fecha seu próprio MVP. KDE + PipeWire em Wayland é a única combinação com execução registrada dos fluxos de mídia no ambiente.

| Perfil | Estado | Evidência e pendência principal |
|---|---|---|
| [KDE + PipeWire](#linux-kde--pipewire-kde-pw) | Validação parcial em Wayland | Na VM Fedora 45 ARM64, o Portal entregou frames de tela, V4L2 e PipeWire capturaram câmera UVC, e houve recuperação após reinício do PipeWire. Playback e monitor foram exercitados com um tom. A confirmação de áudio utilizável do mic segue pendente. |
| [KDE + PulseAudio](#linux-kde--pulseaudio-kde-pa) | Validação no perfil pendente | Existem rotas de câmera e Portal. Faltam streams PulseAudio nativos e execução dos fluxos completos nessa combinação. |
| [GNOME + PipeWire](#linux-gnome--pipewire-gnome-pw) | Validação no perfil pendente | Existem adapters PipeWire reutilizáveis. Faltam execução em GNOME/Mutter com o Portal correspondente e evidência de câmera, áudio e tela nessa combinação. |
| [GNOME + PulseAudio](#linux-gnome--pulseaudio-gnome-pa) | Validação no perfil pendente | Faltam streams PulseAudio nativos e execução em GNOME/Mutter com o Portal correspondente. |

### A fechar no mínimo de cada perfil Linux

- [ ] Identificar em runtime a sessão gráfica, o servidor de áudio e a rota de captura do perfil declarado. Exercitar consentimento, ausência de dispositivo e recuperação. `FND-001..005`, `LIN-001..006`, `LIN-008` conforme aplicáveis.
- [ ] Validar microfone utilizável e reprodução simultânea no backend do perfil, com endpoints, formato, clocks e recuperação. Nos perfis PulseAudio, implementar e exercitar os streams nativos. `AUD-001..004`, `AUD-008`
- [ ] Completar o roundtrip local com câmera real e validar captura de monitor e janela na sessão declarada, com áudio do sistema quando incluído. Registrar a rota de processamento efetivamente usada. `CAM-001..003`, `VID-001..004`, `SHR-001..005`
- [ ] Executar a suíte própria e os fluxos completos pelo laboratório, com repetição, recuperação e reabertura no perfil declarado. `QA-001..003`, `QA-005`, `QA-008`

## Evidência da reorganização hexagonal

A [arquitetura](ARCHITECTURE.md) descreve os Application Services coesos, seus ports, os adapters e a composition root. A camada `media-application` não usa Use Case per Operation: as operações já existentes são métodos de `DeviceService`, `PermissionService`, `DiagnosticsService`, `AudioService`, `CameraService`, `VideoService` e `ScreenSharingService`; lifecycle permanece no objeto `ManagedMediaSession`. A matriz preserva a evidência histórica e aplica os critérios standalone desta versão. Os quatro perfis Linux e o Windows aguardam compilação e execução nativas desta reorganização. O macOS é o foco atual de implementação e validação. Modelos Linux executados no Mac só comprovam política testada com fixtures. Os caminhos existentes de áudio PipeWire e a detecção do servidor Pulse continuam capacidades distintas.

## Estados e regra de evidência

A legenda simplificada da matriz é `V` validado, `P` parcial, `T` pendente e `A` não auditado. O checklist detalhado acrescenta estados para separar código e execução:

| Código | Estado | Regra para atribuir |
|---|---|---|
| `V` | **Validado** | O critério da linha foi cumprido no ambiente indicado, com teste e evidência compatíveis com o que a linha afirma. Limite do dispositivo continua explícito. |
| `P` | **Parcial** | Existe implementação e prova de uma parte do fluxo, mas falta critério de aceite declarado. |
| `I` | **Implementado; execução real pendente** | O código e, quando aplicável, teste de contrato/build existem, mas falta executar a API, perfil, dispositivo ou driver alvo. |
| `T` | **Pendente** | A implementação requerida não foi encontrada ou a fatia ainda não foi construída. |
| `A` | **Não auditado** | Não há evidência suficiente nem da implementação no perfil nem do resultado do runtime. Não inferir suporte. |
| `B` | **Bloqueado** | Um impedimento externo concreto impede o próximo critério; escrever o recurso/decisão que falta e não confundir com trabalho pendente normal. |
| `N/A` | **Não aplicável** | Só para requisito realmente fora da plataforma, com justificativa. Nunca usar para esconder ausência de implementação. |

`V` vale para a capacidade, o critério e o ambiente executado. A evidência distingue contrato, build, API disponível, stream ativo e dispositivo físico. Aceleração exige confirmação no caminho executado. Os comandos e artefatos ficam em [TEST_MATRIX.md](TEST_MATRIX.md) e nas evidências referenciadas.

## Matriz consolidada

As colunas são independentes. Cada linha aponta para os critérios e as evidências dos checklists por alvo.

| Funcionalidade | WIN | MAC | KDE PA | KDE PW | GNOME PA | GNOME PW |
|---|:---:|:---:|:---:|:---:|:---:|:---:|
| Detecção de ambiente (`FND-001`, `LIN-001..008`) | `V` | `V` | `A` | `P` | `A` | `A` |
| Captura de áudio/microfone (`AUD-001`) | `T` | `P` | `T` | `P` | `T` | `I` |
| Reprodução de áudio (`AUD-002`) | `T` | `P` | `T` | `P` | `T` | `I` |
| Captura de áudio do sistema (`AUD-003`) | `T` | `P` | `T` | `P` | `T` | `I` |
| Cancelamento de eco, ruído e ganho (`AUD-006`) | `T` | `T` | `T` | `T` | `T` | `T` |
| Captura de câmera (`CAM-001..003`) | `I` | `P` | `I` | `P` | `I` | `I` |
| Preview nativo (`CAM-004`) | `T` | `V` | `T` | `T` | `T` | `T` |
| Encode de vídeo (`VID-003`) | `I` | `V` | `T` | `T` | `T` | `T` |
| Decode de vídeo (`VID-004`) | `I` | `V` | `T` | `T` | `T` | `T` |
| Captura de monitor (`SHR-001..002`, `SHR-004`) | `I` | `P` | `I` | `P` | `I` | `I` |
| Captura de janela (`SHR-001`, `SHR-003..004`) | `I` | `P` | `I` | `I` | `I` | `I` |
| Tela com áudio do sistema (`SHR-005`) | `T` | `P` | `T` | `P` | `T` | `I` |
| Composição de fontes locais (`VID-006`) | `T` | `P` | `T` | `T` | `T` | `T` |
| Ciclo de vida e recuperação (`FND-004`, `AUD-008`, `CAM-003`, `QA-005`) | `I` | `P` | `I` | `P` | `I` | `I` |
| Fluxos standalone pela API (`QA-008`) | `T` | `P` | `T` | `P` | `T` | `T` |

## Ordem de desenvolvimento e aceite por alvo

| Etapa | Fluxo standalone | Critérios principais |
|---|---|---|
| **0 — Foundation** | Detectar capacidades, selecionar dispositivos e rotas, pedir consentimento explicitamente e gerir ciclo de vida. | `FND-*`, `LIN-*` aplicáveis, `QA-001` |
| **1 — Áudio** | Capturar mic e reproduzir PCM simultaneamente, com formatos, clocks e filas explícitos. | `AUD-001..004`, `AUD-008` |
| **2 — Câmera e vídeo** | Capturar, processar, codificar, decodificar e entregar frames no mesmo processo. | `CAM-001..003`, `VID-001..004` |
| **3 — Captura de tela** | Completar seleção, consentimento, captura, pausa e encerramento. Entregar áudio sincronizado quando fizer parte do perfil. | `SHR-001..005`, `AUD-003` |
| **4 — Aceite standalone** | Demonstrar os fluxos no ambiente real pela API pública, repetir sessões e verificar recuperação e liberação dos recursos. | `QA-002..003`, `QA-005`, `QA-008` |
| **5 — Cobertura e release** | Ampliar cobertura, rodar regressão e soak, publicar baselines e aprovar limites para os alvos de release. | `QA-005..007` e critérios de compatibilidade da matriz |
| **6 — Evolução** | Ampliar fontes, formatos, codecs e aceleração por backend. | Backlog pós-MVP |

### Baselines e critérios mensuráveis

No MVP, exercitar filas limitadas, timestamps, contadores de drop/underrun/overflow e capacidade de abrir uma nova sessão após encerrar a anterior. Para release, registrar limites aceitos de latência local, sincronização, CPU/GPU/RAM, descarte de frames e tempo de recuperação. `QA-006` registra primeiro a medição reproduzível e depois os limites aprovados. As medições publicadas são exploratórias enquanto esses limites estiverem em aberto.

## Catálogo da engine

Os IDs existentes foram preservados onde a capacidade pertence à engine. Os critérios antes ligados a chamadas foram ajustados onde havia um fluxo local correspondente. `QA-008` identifica a prova de ponta a ponta da própria engine. Os IDs históricos de rede e aplicação estão no checklist original.

`P0` é obrigatório para o MVP do alvo quando aplicável ao escopo declarado. `P1` cobre compatibilidade e hardening conforme o estágio. `P2` é pós-MVP. As dependências se referem às capacidades do alvo testado.

### Foundation e runtime Linux

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `FND-001` | 0 · P0 | Identificar OS/versão, arquitetura, sessão e capacidades sem iniciar streams; separar `Unknown`, anunciado, sondado, ativo e falho. | Core `media-core/src/capability.rs`; adapters `media-platform/src/{macos,linux,windows}.rs`; common `tests/common/capability_contracts.rs`; inventários específicos de OS. |
| `FND-002` | 0 · P0 · `FND-001` | Ler permissões sem prompt; solicitar consentimento somente por chamada explícita; representar não decidido, concedido, negado, restrito, cancelado e revogado; nunca contornar Portal/TCC/WGC consent. | macOS `macos/{camera,screen_capture,audio}.rs`; Linux `linux/screencast.rs`; Windows WGC. `tests/macos/permission_denial.rs` injeta negação apenas no processo de teste e valida inventário sem prompt e recusa antes do start; testes de inventário verificam o TCC real sem alterá-lo. Ainda falta repetir denial/revogação real pelo TCC e recovery depois da mudança, inclusive sob stream ativo. |
| `FND-003` | 0 · P0 · `FND-001` | Enumerar input/output/câmeras/fontes compartilháveis, manter identificador estável, selecionar default/explicitamente e reportar ausência sem fallback silencioso. Estado ocupado e recuperação são cobertos por `CAM-003`/`FND-004`. | macOS `macos/{camera.rs,audio.rs,screen_capture.rs}`; Linux `linux.rs`, `linux/v4l2_capture.rs`; Windows `windows/media_foundation.rs`, `camera_capture.rs`; testes inventory/switch por OS. |
| `FND-004` | 0/5 · P0 · `FND-002..003` | Start/stop/cancel idempotentes; timeout de startup; cleanup após falha parcial; recuperação limitada e observável de desconexão/restart; reabrir recurso sem leak. | Core `media-core/src/session.rs`; adapters específicos; common `tests/common/lifecycle_contracts.rs`; testes `tests/macos/*lifecycle*`, `camera_queue_pressure_cleanup.rs`, Linux PipeWire recovery e Windows capture lifecycle. |
| `FND-005` | 0 · P0 · `FND-001..004` | Relatório inclui backend ativo, estágio de evidência, formato, dispositivo, permissão, falha original, métricas, cópias/readbacks e motivo de fallback; não inferir atividade de build/API anunciada. | `media-core/src/{capability.rs,metrics.rs}`; `media-platform/src/lib.rs::collect_host_report`; testes common capability e inventários. |
| `LIN-001` | 0 · P0 · `FND-001` | Identificar o compositor do perfil declarado usando conexão, protocolo ou owner D-Bus. Tratar timeout e compositor desconhecido explicitamente. | Modelo `media-platform/src/linux_model.rs`; probes `media-platform/src/linux.rs`; testes `tests/linux/{compositor_detection.rs,desktop_hints.rs,runtime_detection.rs}`. GNOME runtime ainda não auditado. |
| `LIN-002` | 0 · P0 · `LIN-001` | Identificar a sessão gráfica declarada por probes ativos. Registrar Wayland, X11/Xorg, XWayland/misto, headless ou estado ambíguo conforme observado. | Modelo `media-platform/src/linux_model.rs`; probes `media-platform/src/linux.rs`; testes `tests/linux/{runtime_detection.rs,x11_extensions.rs,live_runtime_probe.rs}`. Runtime registrado é KDE Wayland/XWayland, não X11 puro. |
| `LIN-003` | 0 · P0 · `FND-001` | Confirmar o servidor de áudio ativo do perfil e distinguir PulseAudio real, `pipewire-pulse` e PipeWire nativo. Registrar outros backends detectados quando relevantes. | Modelo `media-platform/src/linux_model.rs`; probes `media-platform/src/linux.rs`; testes `tests/linux/{audio_backend_detection.rs,runtime_detection.rs}`. Há probe Pulse, mas não adapter de stream PulseAudio. |
| `LIN-004` | 0/3 · P0 · `LIN-001..002` | Detectar serviço/interface/versão/backend Portal; abrir picker com consentimento; distinguir ausente, negado, cancelado, timeout, FD inválido e stream iniciado; respeitar Portal obrigatório em Wayland/XWayland. | Rota/modelo `media-platform/src/linux_model.rs`; adapter `media-platform/src/linux/screencast.rs`; testes `tests/linux/{screen_capture_route.rs,kde_wayland_pipewire/portal_backend.rs,portal_screen_capture.rs}`. |
| `LIN-005` | 0/3/5 · P0 quando a rota usar PipeWire · `LIN-003` para áudio e `LIN-004` para captura via Portal | Identificar o grafo ativo, negociar formato e tipo de memória disponíveis e exercitar recuperação de node removido ou restart dentro do consentimento. | Modelo `media-platform/src/linux_model.rs`; adapters `media-platform/src/linux/{screencast.rs,video_capture.rs,audio_capture.rs,audio_playback.rs}`; testes em `tests/linux/kde_wayland_pipewire/`. DMA-BUF import ainda não existe. |
| `LIN-006` | 0/2 · P0 · `FND-003` | Quando o alvo usar V4L2, distinguir nó indisponível, ocupado e removido. Negociar o modo single-planar ou multi-planar disponível e reportar cópias/fallback. | `media-platform/src/linux/v4l2_capture.rs`; `tests/linux/v4l2_capture.rs`; captura física registrada somente para single-planar MMAP em KDE/PW. |
| `LIN-007` | 0/2/5 · P1 · `FND-001` | Inventariar GPU/vendor/API/driver; testar import de formato/modifier e sincronização por device; distinguir software renderer de hardware ativo; validar fallback por incapacidade real. | Probe `media-platform/src/linux.rs`; política/modelo `media-platform/src/linux_model.rs`; testes `tests/linux/{gpu_vendor_detection.rs,vulkan_extensions.rs}`. Vulkan anunciado/`llvmpipe` não prova aceleração nem DMA-BUF. |
| `LIN-008` | 0 · P0 · `LIN-001..006` aplicáveis | Identificar automaticamente o perfil em execução por fontes independentes e explicar a rota escolhida. Híbridos/ambíguos geram estado explícito. Comprovar a seleção no perfil declarado. | Existe `select_linux_audio_backend` e classificação no core/adapters. O seletor completo está pendente. |

### Audio Engine

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `AUD-001` | 1 · P0 · `FND-002..004` | Capturar microfone em dispositivo selecionado; entregar blocos bounded com sample rate, canais, sequência e timestamp; stop/restart e permissão verificáveis. | macOS `media-platform/src/macos/audio/{capture.rs}`; Linux `linux/audio_capture.rs` (PipeWire); Windows sem adapter de áudio. Testes Mac `audio_capture_lifecycle.rs`, `audio_acoustic_loopback.rs`; Linux `kde_wayland_pipewire/pipewire_audio_capture.rs`. |
| `AUD-002` | 1 · P0 · `FND-003..004` | Reproduzir PCM fornecido pelo consumidor por um endpoint selecionado, inclusive com mic ativo. Exercitar fila limitada, underflow explícito e mute/stop seguros. | macOS `macos/audio/playback.rs`, Linux `linux/audio_playback.rs` (PipeWire). Testes `audio_playback_lifecycle.rs` e `pipewire_audio_playback.rs`. Windows sem adapter. |
| `AUD-003` | 3 · P0 quando incluído · `FND-002` | Capturar PCM do sistema com fonte e consentimento observáveis. Exercitar stop e revogação. Sincronização com tela em `SHR-005`. | macOS `macos/audio/system_capture.rs` com tela + tap exercitados. Linux PipeWire captura o monitor isoladamente. Windows sem WASAPI loopback. |
| `AUD-004` | 1 · P0 · `AUD-001..002` | Negociar e reportar formato, taxa e canais; conversões e resampling explícitos; limitar pools e medir conversão; não assumir que todo dispositivo entrega F32 igual. | Core `media-core/src/audio.rs` expõe `AudioFormatConverter`, com resampling linear e conversão de canais em buffer limitado fornecido pelo chamador, sem alocação na função. Testes comuns `audio_contracts.rs`; teste físico Mac mediu o caso 48 kHz estéreo→44,1 kHz estéreo em 68 blocos por ciclo. Linux PipeWire já entrega F32; Windows não tem adapter de áudio. |
| `AUD-006` | 6 · P2 · `AUD-001..002`, `AUD-008` | Para cenários que exigem AEC, usar referência alinhada ao playout e medir redução de eco e qualidade de voz. Avaliar NR e AGC separadamente. | AEC/NR/AGC pendentes. O áudio simultâneo do MVP pode ser validado com fones ou outro roteamento controlado. |
| `AUD-008` | 1/4 · P0 · `AUD-001..002`, `AUD-004` | Preservar ou normalizar clocks. Publicar skew, jitter, latência observada e underrun/overrun. Exercitar repetição e restart locais com filas limitadas e sem desvio progressivo no ensaio. | `media_clock_synchronization.rs` mediu 10 s/200 amostras no Mac, mediana 36 ms, p95 63 ms e drift −49 ms, sem fallback/overflow. Tela + áudio do sistema e playback registraram skew mediano de 8,5–8,7 ms e p95 de 16,2 ms. KDE/PW exercitou recuperação PipeWire. Soak prolongado pendente. |

### Camera Engine

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `CAM-001` | 0/2 · P0 · `FND-002..003` | Enumerar câmera por ID estável, ler e pedir permissão explicitamente, selecionar sem fallback silencioso e distinguir ausência/denial. | macOS `macos/camera.rs`; Linux `linux/v4l2_capture.rs`; Windows `windows/media_foundation/camera_capture.rs`. Testes Mac inventory/lifecycle, Linux V4L2, Windows MF inventory/camera. |
| `CAM-002` | 2 · P0 · `CAM-001` | Iniciar captura nativa e negociar resolução, FPS e pixel format; entregar metadata real e restaurar estado anterior ou falhar claramente. | macOS AVFoundation cobriu 120 capturas de modos/FPS em três dispositivos: C920 e câmera integrada entregaram os modos solicitados; a Iriun ficou limitada pela fonte virtual (1280×720, cerca de 0,81 FPS). Linux V4L2 single-planar/PipeWire; Windows Source Reader implementado, stream físico não iniciado. Ver camera_modes_fps_and_recovery.rs e os testes por plataforma. |
| `CAM-003` | 2/5 · P0 · `CAM-002` | Trocar câmera e exercitar falha parcial, limpeza e redescoberta. Com câmera removível, testar desconexão e reabertura. Registrar o comportamento de acesso concorrente oferecido pelo backend. | **macOS validado** por testes físicos dedicados: troca de câmeras; ID ausente sem fallback; concorrência de captura; USB unplug com `DeviceDisconnected` e remoção do inventário; redescoberta/reabertura após reconectar; cleanup após pressão de fila; falha injetada após lease de modo alternativo com restauração de formato/FPS e dois frames após reabrir. A repetição adicional que combina USB hotplug e lease ativa está compilada, mas ainda aguarda evento físico; o ramo exclusivo `DeviceBusy` não ocorreu porque AVFoundation permitiu concorrência com Photo Booth. Linux hotplug pendente; Windows stream físico pendente. Ver `TEST_MATRIX.md` e evidências em `evidence/macos/camera-usb-hotplug/` e `evidence/macos/camera-partial-startup-cleanup/`. |
| `CAM-004` | 2 · P1 · `CAM-002` | Preview diagnóstico nativo com resize, HiDPI, oclusão e fechamento, preservando funcionamento headless. | Mac AppKit/CAMetalLayer em `media-engine-lab/src/macos_preview.rs` e `tests/macos/preview_window_lifecycle.rs`. Presenter Windows/Linux pendente. |
| `CAM-005` | 2 · P1 · `CAM-002` | Reportar timestamps, orientação/espelhamento e colorimetria reais; preservar ownership/lifetime; validar frames após mudança de formato/dispositivo. | Mac `macos/{camera.rs,core_video.rs,clock.rs}`; Linux PipeWire/V4L2; Windows `camera_capture.rs`. Testes Mac `media_clock_synchronization.rs`, `color_metadata.rs`; orientação e outros perfis pendentes. |
| `CAM-006` | 2 · P1 · `VID-002..003` | Na rota acelerada anunciada, encadear superfície da câmera ao processador/encoder, reter a referência até o consumidor terminar e medir cópias/readback. | Mac AVFoundation→Metal→VideoToolbox passou localmente. Windows preserva IMFSample/D3D identity, com pipeline GPU ainda sem prova. Linux copia para CPU. Ver os testes de câmera, Metal e VideoToolbox. |

### Video Engine

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `VID-001` | 2/5 · P0 · `CAM-002` | Pools/filas limitados, pacing e drop policy explícita, metadata/clock por frame, contagem de drops/backpressure e liberação fora de callbacks realtime. | Core `frame.rs`, `video_queue.rs`, `metrics.rs`; adapters Mac/Linux/Windows. Testes `tests/common/{video_frame_contracts.rs,video_queue_contracts.rs}` e pipelines por OS. |
| `VID-002` | 2/6 · P0 · `VID-001` | Processar o formato mínimo do alvo. Usar surfaces nativas em GPU quando compatíveis e reportar rota, conversão, sincronização e cópias. A rota CPU documentada pode atender o mínimo onde for a compatível. | Mac Metal `macos/{metal_import.rs,metal_process.rs}` exercitado. Linux Vulkan inventariado sem import de DMA-BUF. Windows D3D11 em WGC/MF com processamento ainda sem validação. |
| `VID-003` | 2 · P0 · `VID-001..002` | Codificar frames reais numa configuração documentada do codec escolhido para o alvo. Confirmar backend efetivo, reportar fallback, limitar saída e testar falha/reconfiguração aplicável. | Mac `macos/video_toolbox.rs` com HW H.264/HEVC confirmado neste M4. Windows `codec_sessions.rs` com roundtrip sintético H.264 em MFT software. Linux somente inventário/probe. |
| `VID-004` | 2 · P0 · `VID-003` | Decodificar pacotes do roundtrip local e entregar frames válidos com formato, timestamps e liberação observáveis. Confirmar aceleração quando usada ou identificar fallback. | Mac `macos/video_toolbox_decoder.rs` hardware H.264/HEVC. Windows validou H.264 MFT software com entrada sintética. Linux sem decoder adapter. |
| `VID-006` | 2/6 · P1 · `VID-002` | Compor fontes locais independentes, com formato, sincronização e liberação das superfícies verificáveis. | Mac `metal_process.rs` aceita até nove tiles de formato conhecido. Composição sintética e algumas fontes físicas já foram exercitadas. Fontes físicas independentes sincronizadas e compositor Linux/Windows seguem pendentes. |

### Captura de tela, janela e áudio do sistema

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `SHR-001` | 0/3 · P0 · `FND-002` | Enumerar/select monitor, window ou app conforme OS; consentimento, cancelamento, permissão/revogação e ID do alvo observáveis; não selecionar sem consentimento. | Mac ScreenCaptureKit/AppKit picker; Linux Portal; Windows WGC monitor/window API. Tests Mac `screen_content_picker.rs`, Linux `portal_screen_capture.rs`, Windows `graphics_capture.rs`. |
| `SHR-002` | 3 · P0 · `SHR-001` | Capturar monitor real em frames limitados, preservar timestamps/surface e parar/recuperar; validar escala/resolução e bloqueio/tela indisponível. | Mac ScreenCaptureKit real→Metal; KDE/PW Portal real em CPU; WGC Windows implementado, sem frame real. |
| `SHR-003` | 3 · P0 · `SHR-001` | Capturar janela/app permitidos e entregar frame do source/alvo real; lifecycle ao fechar/ocultar/mover é critério de `SHR-004`. | Mac `screen_capture.rs`/AppKit harness validado para window e app; Linux Portal path genérico sem prova de janela no perfil; WGC Windows implementado sem captura real. |
| `SHR-004` | 3/4 · P0 · `SHR-002` e `SHR-003` quando aplicável | Exercitar pausa/retomada, fechamento ou perda da origem e reabertura. Validar mudanças de escala e resolução que afetam os fluxos declarados. Cursor e cobertura ampliada de modos entram no hardening. | Mac passou resize, HiDPI 1×↔2×, oclusão, mudança entre monitores e pause/resume. Hotplug e perda/fechamento da origem pendentes. WGC trata Closed/frame pool e aguarda execução real. [Evidência Mac](evidence/macos/screen-capture-pause-resume/2026-12-03/run-01.json) |
| `SHR-005` | 3 · P0 quando incluído · `AUD-003`, `AUD-008`, `SHR-002` | Entregar frames da tela e PCM do sistema na mesma sessão local, com fontes consentidas, timestamps alinháveis e controle independente da faixa de áudio. Provar encerramento e reinício da sessão. | Mac `start_capture_with_system_audio` gerencia ScreenCaptureKit e CoreAudio process tap juntos. Captura simultânea, clocks e restart exercitados. Controles de áudio e consentimento parciais. Linux PipeWire monitor separado. Windows WASAPI ausente. [Evidência Mac](evidence/macos/screen-share-system-audio/2026-12-03/run-01.json) |

### Testes, confiabilidade e desempenho

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `QA-001` | 0 · P0 · `FND-*` | Executar contratos comuns no alvo. Cobrir sucesso, limites, permissão, timeout, overflow, stop, erro e recuperação. | `tests/common/` e `tests/Cargo.toml`. |
| `QA-002` | 4 · P0 | Validar streams e dispositivos físicos relevantes do perfil. Registrar se cada resultado veio de build, probe, fixture, stream real ou hardware ativo. | `tests/{macos,linux,windows}/` e [TEST_MATRIX.md](TEST_MATRIX.md). |
| `QA-003` | 0/4 · P0 Linux · requisitos `LIN-*` aplicáveis | Executar suíte da combinação desktop, sessão gráfica e servidor de áudio declarada. Registrar evidência independente a cada combinação adicionada. | Fixtures em `tests/linux/*.rs` e árvore física `tests/linux/kde_wayland_pipewire/`. Os outros três perfis aguardam execuções próprias. |
| `QA-005` | 4/5 · P0 · `FND-004` | No MVP, repetir os fluxos aplicáveis, exercitar recuperação e verificar se sessões, dispositivos, filas e superfícies encerram e reabrem. Para hardening, executar soak com duração e carga documentadas. | Preview Mac de 15 min e ciclos de captura/playback. KDE/PW exercitou recuperação PipeWire. |
| `QA-006` | 5 · P1 · `QA-002`, `QA-008` | Medir baseline de latência local, skew A/V, CPU/GPU/RAM, drops/jitter e tempo de recuperação por alvo. Publicar configuração e artefatos para aprovar limites de release. | [PERFORMANCE_BASELINE.md](PERFORMANCE_BASELINE.md) tem medições Mac e métricas KDE/PW. Limites de release em aberto. |
| `QA-007` | 5 · P1 · `QA-001..003`, `QA-005`, `QA-008` | Executar regressão automatizada nos alvos de release. Registrar execuções físicas/manuais separadamente quando dependem de dispositivos ou consentimento. | A matriz de testes registra execuções locais e lacunas de CI. |
| `QA-008` | 4 · P0 · `QA-001..002`, `QA-005` | Validar fluxos mínimos de áudio, vídeo e tela pela API pública ou pelo lab, com entrada e saída observáveis, configuração do alvo e repetição após stop. | Mac tem roundtrip de vídeo e sessões físicas de áudio/tela. KDE/PW tem streams e recovery parciais. O conjunto mínimo ainda precisa ser comprovado por alvo. |

## Checklists independentes por ambiente

Os critérios são os IDs do catálogo acima. A atribuição de estado vale somente para o alvo indicado. O identificador deve ser movido de estado individualmente ao surgir nova prova; não propagar automaticamente a conclusão de um SO, desktop, servidor de áudio ou GPU para outro.

### Windows 11 (`WIN`)

Host ARM64 Windows 11 Pro em VM VMware. A validação registrada inclui build/testes no host, inventário Media Foundation, roundtrip sintético H.264 via MFT software e probe WGC; nenhum fluxo de câmera ou captura de tela real foi iniciado. MFTs observados indicaram `hardware=false`.

| Área | Estado por ID | Evidência / pendência neste alvo |
|---|---|---|
| Foundation | `FND-001=V`; `FND-002=I`; `FND-003=P`; `FND-004=I`; `FND-005=V` | Inventário MF e dados host passam; API de seleção/captura Source Reader existe, mas sem câmera ativa. Permissão e recuperação física continuam pendentes. |
| Linux runtime | `LIN-001..008=N/A` | Requisitos específicos de runtime Linux não se aplicam ao host Windows. |
| Áudio | `AUD-001..004=T`; `AUD-006=T`; `AUD-008=T` | Nenhum adapter WASAPI/capture/playback/loopback encontrado. |
| Câmera | `CAM-001=P`; `CAM-002=I`; `CAM-003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=I` | Inventário enumerou câmera e Source Reader está implementado; falta capturar dispositivo real, validar lifecycle e conectar D3D/encoder. |
| Vídeo | `VID-001=I`; `VID-002=I`; `VID-003=I`; `VID-004=I`; `VID-006=T` | MFT H.264 software fez roundtrip sintético; seleção HW e sessions MFT existem sem prova de aceleração. WGC fornece surfaces D3D. O compositor local segue pendente. |
| Compartilhamento | `SHR-001..004=I`; `SHR-005=T` | WGC monitor/janela implementado; `IsSupported=true`, captura real ignorada por consentimento/sessão interativa. WASAPI segue pendente. |
| Qualidade | `QA-001=V`; `QA-002=P`; `QA-003=N/A`; `QA-005=I`; `QA-006=T`; `QA-007=T`; `QA-008=T` | Suíte workspace no host passou e MF/MFT/probe WGC foram exercitados; câmera/WGC reais, fluxos locais pela API, baseline e CI seguem pendentes. Detalhes em `README.md`, `PLATFORM_CAPABILITIES.md` e `TEST_MATRIX.md`. |

### macOS (`MAC`)

Este é o foco atual D-019. Evidência física cobre o MacBook Pro Apple M4 e os devices disponíveis; os estados abaixo não generalizam para outros modelos, versões, permissões ou displays.

| Área | Estado por ID | Evidência / pendência neste alvo |
|---|---|---|
| Foundation | `FND-001=V`; `FND-002=P`; `FND-003=V`; `FND-004=P`; `FND-005=V` | Inventário Metal/AVFoundation/CoreAudio/ScreenCaptureKit é passivo e seleciona device por ID. `tests/macos/permission_denial.rs` passou com os ramos negados injetados isoladamente: inventário não pede permissão e câmera, microfone e tela recusam start sem abrir stream; a execução não alterou TCC real. A leitura live deste Mac reporta câmera/microfone/tela autorizados. Ainda faltam testar negar/revogar no TCC real e a reação de streams ativos; o TCC retorna `denied` após revogação e Screen Recording só oferece preflight autorizado/não autorizado. Falha parcial de câmera pós-lease já restaurou modo/FPS; recovery TCC e os demais adapters ainda faltam. |
| Linux runtime | `LIN-001..008=N/A` | Requisitos específicos de runtime Linux não se aplicam ao Mac; modelos Linux executados no Mac continuam sendo fixtures, não runtime. |
| Áudio | `AUD-001=P`; `AUD-002=P`; `AUD-003=P`; `AUD-004=P`; `AUD-006=T`; `AUD-008=P` | Microfone e playback passaram no loopback acústico. A nova composição `ScreenSharingService` + CoreAudio process tap + AudioQueue playback passou fisicamente por dois ciclos; 48 kHz estéreo de captura foi convertido para 44,1 kHz estéreo em 68 blocos por ciclo. Os dois streams usam host monotonic nanoseconds; skew do timestamp mais próximo entre fluxos teve mediana 8,5–8,7 ms e p95 16,2 ms, sem fallback, overflow de fila ou starvation, e cleanup limpo ([evidência](evidence/macos/screen-share-system-audio/2026-12-03/run-01.json)). O playback registrou dois callbacks silenciosos durante startup. A cobertura restante inclui outros endpoints, troca/recuperação e duração sustentada. A latência local ponta a ponta ainda precisa ser medida. |
| Câmera | `CAM-001=P`; `CAM-002=V`; `CAM-003=V`; `CAM-004=V`; `CAM-005=P`; `CAM-006=V` | 120 capturas modo/FPS em três câmeras, alternância entre cada dispositivo, ID obsoleto sem fallback, fila cheia com reopen, concorrência entre processos, preview Metal e pipeline câmera→GPU/VideoToolbox foram exercitados. Em 03/12, a remoção USB da C920 durante streaming foi detectada pelo IOKit: `DeviceDisconnected`, ID ausente e abertura por ID ausente recusada; após reconectar, o lab capturou 105 frames em 5 s. A falha pós-lease foi injetada depois de selecionar `160x90 yuvs`; formato/FPS foram restaurados e a câmera reabriu com dois frames nativos ([evidência](evidence/macos/camera-partial-startup-cleanup/2026-12-03/run-01.json)). A captura concorrente com Photo Booth também passou. Uma execução integrada adicional, que combina USB hotplug e lease ativa, segue pendente; o ramo exclusivo `DeviceBusy` não ocorreu neste hardware ([tentativa sem evento](evidence/macos/camera-usb-hotplug/2026-12-03/run-02.json)). Orientação/espelhamento completo segue pendente em CAM-005. |
| Vídeo | `VID-001=V`; `VID-002=V`; `VID-003=V`; `VID-004=V`; `VID-006=P` | Filas/import Metal/conversão e composição multi-tile passaram; VideoToolbox H.264/HEVC acelerado foi confirmado neste Mac. Captura física HDR ScreenCaptureKit passou nos presets Canonical/Local no display Liquid Retina XDR interno: P010 full 10-bit, Display P3/PQ, sem rejeições, importação IOSurface→Metal e dois tone maps; fixtures Display P3/BT.2020 com PQ/HLG preservaram ordem e neutralidade dos pixels. Conteúdo de filme HDR, metadata HLG física e luminância visual ainda não foram ensaiados. A sincronização de múltiplas fontes locais independentes segue parcial. |
| Compartilhamento | `SHR-001=P`; `SHR-002=V`; `SHR-003=V`; `SHR-004=P`; `SHR-005=P` | Picker de display/janela/app e captura ScreenCaptureKit→Metal passaram em alvos anteriores. Em 03/12, os dois displays reportados como compartilháveis (IDs 3 e 2; 3440×1440 e 1920×1080) entregaram um frame NV12 cada, importado em Metal e processado sem rejeição, com stop limpo ([evidência](evidence/macos/multi-display-capture/2026-12-03/run-01.json)). Preview validou resize, HiDPI 1×↔2×, oclusão e mudança de monitor. Pause/resume do mesmo stream passou fisicamente ([evidência](evidence/macos/screen-capture-pause-resume/2026-12-03/run-01.json)); `SHR-004` segue parcial por cursor, FPS sustentado, hotplug, fechamento/perda de source. `SHR-005` iniciou tela e tap CoreAudio juntos com clocks alinhados e restart limpo em dois ciclos ([evidência](evidence/macos/screen-share-system-audio/2026-12-03/run-01.json)); Controles locais de áudio e consentimento ainda faltam. |
| Qualidade | `QA-001=V`; `QA-002=P`; `QA-003=N/A`; `QA-005=P`; `QA-006=P`; `QA-007=T`; `QA-008=P` | Workspace e verificações locais registradas passaram; há soak de preview de 15 minutos e benchmarks exploratórios, com fluxos completos, baseline, estabilidade dos demais caminhos e CI ainda parciais ou pendentes. Evidências precisas permanecem em `TEST_MATRIX.md`, `PERFORMANCE_BASELINE.md` e `evidence/macos/`. |

### Linux KDE + PulseAudio (`KDE PA`)

Perfil só vale quando o servidor de áudio é PulseAudio nativo. A sessão Fedora documentada era KDE/Wayland + PipeWire; não usar aquela execução como evidência deste perfil. Nenhum runtime KDE+PulseAudio real está registrado.

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001..002=I`; `FND-003..005=I` | Detectors/relatórios e contratos existem, mas não foram executados juntos em KDE+PulseAudio real. |
| Detecção Linux | `LIN-001..007=I`; `LIN-008=P` | Modelos identificam compositor, sessão, Portal, servidores, V4L2 e GPU; execução KDE+PipeWire não transfere evidência ao perfil Pulse. Existe seleção de servidor de áudio, falta selecionar e validar perfil composto automaticamente. |
| Áudio | `AUD-001..004=T`; `AUD-006=T`; `AUD-008=T` | Não há adapter de captura/reprodução PulseAudio; teste de protocolo/servidor não substitui streams de entrada/saída. |
| Câmera | `CAM-001=I`; `CAM-002=I`; `CAM-003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=T` | V4L2 single-planar/MMAP está no adapter, mas nenhuma câmera foi validada neste perfil. |
| Vídeo | `VID-001=I`; `VID-002..004=T`; `VID-006=T` | Filas e captura CPU existem; faltam importação GPU, codec ativo e compositor. |
| Compartilhamento | `SHR-001..004=I`; `SHR-005=T` | Código Portal/PipeWire existe, mas picker/captura não foi exercitado sob servidor PulseAudio nativo; áudio local do sistema pendente. |
| Qualidade | `QA-001=I`; `QA-002=I`; `QA-003=I`; `QA-005=I`; `QA-006=I`; `QA-007=T`; `QA-008=T` | Contratos comuns foram executados em Linux; suíte/runtime, fluxos locais, baseline e CI seguem pendentes neste perfil. Criar e executar `tests/linux/kde_pulseaudio/`. |

### Linux KDE + PipeWire (`KDE PW`)

Evidência runtime disponível: Fedora 45 `aarch64`, KDE Plasma/KWin, Wayland com XWayland, PipeWire, Portal `kde` ScreenCast v6 e GPU `llvmpipe`. Não havia sessão X11 pura nem GPU acelerada comprovada.

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001=P`; `FND-002=P`; `FND-003=P`; `FND-004=P`; `FND-005=V` | Runtime/KWin/Portal/PipeWire e relatórios foram observados; permissão de tela inicial funciona. Falta lifecycle de permissão, devices e recuperação completos. |
| Detecção Linux | `LIN-001=P`; `LIN-002=P`; `LIN-003=V`; `LIN-004=V`; `LIN-005=P`; `LIN-006=P`; `LIN-007=P`; `LIN-008=P` | KDE+Wayland/XWayland e PipeWire identificados; Portal real usado. PipeWire reiniciado durante stream de áudio/tela e houve recuperação. V4L2 é single-planar; GPU `llvmpipe`; seleção automática completa e X11 puro pendentes. |
| Áudio | `AUD-001=P`; `AUD-002=P`; `AUD-003=P`; `AUD-004=P`; `AUD-006=T`; `AUD-008=P` | Microfone abriu stream, mas samples ficaram silenciosos; playback/monitor detectaram tom e trocaram 144.000 frames. A captura de sistema não está ligada à tela; faltam amostras de mic audíveis e medidas A/V longas. |
| Câmera | `CAM-001=P`; `CAM-002=P`; `CAM-003=P`; `CAM-004=T`; `CAM-005=P`; `CAM-006=T` | UVC física foi capturada por V4L2 e PipeWire com cópias CPU e timestamps. Falta hotplug, busy, multi-planar, preview, import GPU e conexão ao encoder. |
| Vídeo | `VID-001=P`; `VID-002..004=T`; `VID-006=T` | Frames/filas limitados e métricas CPU existem; Importação DMA-BUF, codecs e composição permanecem pendentes neste perfil. |
| Compartilhamento | `SHR-001=P`; `SHR-002=P`; `SHR-003=I`; `SHR-004=I`; `SHR-005=P` | Portal entregou frames de tela reais e retomou após restart PipeWire; payload foi mapeado/copiado para CPU. Janela não foi comprovada separadamente. Áudio monitor testado isoladamente, pendente de sincronização com a captura de tela. |
| Qualidade | `QA-001=V`; `QA-002=P`; `QA-003=P`; `QA-005=P`; `QA-006=P`; `QA-007=T`; `QA-008=P` | Suíte Linux na VM passou; Portal, câmera UVC e recovery PipeWire ativos foram exercitados. É o único perfil Linux com runtime registrado. X11, GPU, conclusão dos fluxos locais, baseline e CI seguem pendentes nas combinações aplicáveis. |

### Linux GNOME + PulseAudio (`GNOME PA`)

Nenhum runtime GNOME+PulseAudio real está registrado. Não aplicar resultados KDE nem classificar `pipewire-pulse` como PulseAudio nativo.

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001..005=I` | Core e probes Linux existem; sem execução em sessão GNOME+PulseAudio. |
| Detecção Linux | `LIN-001..007=I`; `LIN-008=P` | Testes fixtures/modelos e código de probes existem; GNOME/Mutter, daemon Pulse real, Portal/backend e seleção automática composta não foram validados juntos. |
| Áudio | `AUD-001..004=T`; `AUD-006=T`; `AUD-008=T` | Não há adapter de streams PulseAudio; captura/reprodução/loopback e AEC pendentes. |
| Câmera | `CAM-001..003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=T` | V4L2 e contracts de frames existem, mas nenhum device/session deste perfil foi testado. |
| Vídeo | `VID-001=I`; `VID-002..004=T`; `VID-006=T` | Código de fila/captura CPU existe com GPU, codec e compositor pendentes no perfil. |
| Compartilhamento | `SHR-001..004=I`; `SHR-005=T` | Código Portal existe, mas nenhum Portal GNOME/session/stream deste perfil foi iniciado; Pulse loopback associado à tela segue pendente. |
| Qualidade | `QA-001=I`; `QA-002=I`; `QA-003=I`; `QA-005=I`; `QA-006=I`; `QA-007=T`; `QA-008=T` | Contratos comuns passaram em outra configuração Linux. Suíte de perfil, runtime, fluxos locais, baseline e CI seguem pendentes. Criar e executar `tests/linux/gnome_pulseaudio/`. |

### Linux GNOME + PipeWire (`GNOME PW`)

Nenhum runtime GNOME+PipeWire está registrado. O adapter PipeWire e os casos exercitados no KDE são implementação compartilhável, não prova de GNOME Shell/Mutter, backend Portal GNOME, WirePlumber ou comportamento real deste perfil.

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001..005=I` | Core e adapters existem; desktop/sessão, permissions e devices deste perfil não foram executados. |
| Detecção Linux | `LIN-001..007=I`; `LIN-008=P` | Código de detecção e PipeWire/Portal existe e tem fixtures/KDE tests; GNOME/Mutter/portal backend e seleção completa não foram testados neste runtime. |
| Áudio | `AUD-001..003=I`; `AUD-004=P`; `AUD-006=T`; `AUD-008=T` | Adapter PipeWire para captura, playback e monitor existe; todos os resultados disponíveis são KDE/PW. Formato negociado, clocks e latência integrados seguem pendentes. |
| Câmera | `CAM-001..003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=T` | Source PipeWire e V4L2 existem mas não foram executados em GNOME; sem preview/GPU/encoder neste perfil. |
| Vídeo | `VID-001=I`; `VID-002..004=T`; `VID-006=T` | Frames e filas CPU do adapter são reaproveitáveis; GPU, encoder, decoder e compositor ainda aguardam validação. |
| Compartilhamento | `SHR-001..005=I` | Portal/PipeWire monitor e captura de sistema estão codificados, mas nenhum stream GNOME real foi provado; áudio do sistema ainda precisa ser associado à sessão de captura. |
| Qualidade | `QA-001=I`; `QA-002=I`; `QA-003=I`; `QA-005=I`; `QA-006=I`; `QA-007=T`; `QA-008=T` | Contratos comuns executaram em Linux sob outro runtime; criar suite independente, executar GNOME+PipeWire real e validar fluxos locais, baseline e CI. Criar `tests/linux/gnome_pipewire/`. |

## Detecção automática de ambiente Linux — checklist comum dos quatro perfis

A detecção não pode depender somente de `XDG_CURRENT_DESKTOP`, `XDG_SESSION_TYPE`, presença de pacote ou nome de executável. O adapter deve confrontar hints com conexão/protocolo Wayland/X11, owners D-Bus, identidade do servidor de áudio, PipeWire registry, Portal configurado/ativo, devices e GPU. Desktop, sessão gráfica, áudio, captura Portal, câmera e GPU são eixos separados; caso híbrido ou evidência contraditória permanece `Unknown`/ambígua e deve explicar por quê, sem selecionar silenciosamente o caminho mais conveniente.

| Gate | Estado da implementação/teste | Estado de execução |
|---|---|---|
| Distinguir Wayland, X11, XWayland/misto, headless, desconhecido e hints contraditórios por evidência de conexão/protocolo. | **Implementado/testado com fixtures:** `media-platform/src/linux_model.rs`, probes em `media-platform/src/linux.rs`, `tests/linux/runtime_detection.rs` e `x11_extensions.rs`. | KDE Fedora real confirmou Wayland + XWayland; X11 puro, outros desktops e headless live não foram auditados por perfil. |
| Identificar KDE/KWin, GNOME/Mutter, wlroots e compositor desconhecido por protocolos/owners D-Bus; ausência/timeout é resultado próprio. | **Implementado parcialmente/testado com fixtures:** `tests/linux/compositor_detection.rs`, `desktop_hints.rs`; a evidência live é KDE. | GNOME/Mutter e wlroots reais não auditados. |
| Distinguir PulseAudio nativo de `pipewire-pulse`, PipeWire nativo, ALSA e JACK sem iniciar services; detectar input/output existentes. | **Implementado parcialmente/testado:** classificação Pulse e prioridade de backend têm fixtures em `tests/linux/audio_backend_detection.rs`; PipeWire, ALSA e JACK são sondados. Não há adapter de áudio Pulse stream. | PipeWire nativo foi observado em KDE/PW; PulseAudio nativo e compatibilidade `pipewire-pulse` por perfil não foram validados em host real. |
| Detectar Portal service/interface/versão, backend selecionado, cancelamento, FD e negociação de stream. | **Implementado/testado** em modelos e Portal KDE; falhas/versões cobertas por contrato. | KDE Portal v6 capturou frames na VM; GNOME portal backend, Pulse profiles, X11 puro, consentimento repetido/revogado continuam pendentes. |
| Descobrir PipeWire server/core/registry/nodes e MemPtr/MemFd/DmaBuf/MemId; detectar restart/removal e diferenciar captura ativa de capacidade anunciada. | **Implementado/testado parcialmente**; `tests/linux/kde_wayland_pipewire/` cobre memória/streams/recovery. | Runtime de áudio/tela/câmera e recovery foi provado em KDE/PW; DMA-BUF import e outros perfis pendentes. |
| Inventariar V4L2, formatos, acesso, single/multi-planar e erro de device; inventariar Vulkan vendor/API/extensões/driver sem alegar importação real. | **Implementado parcialmente/testado** com fixtures `v4l2_capture.rs`, `gpu_vendor_detection.rs`, `vulkan_extensions.rs`. | UVC física passou somente V4L2 single-planar MMAP e PipeWire Video/Source em KDE/PW; GPU observada `llvmpipe`. |
| Selecionar automaticamente `KDE PA`, `KDE PW`, `GNOME PA` ou `GNOME PW` a partir das evidências independentes; classificar ambientes híbridos/ambíguos e explicar seleção/fallback. | **Pendente como seletor completo.** `select_linux_audio_backend` seleciona rota de áudio a partir de booleans/identidade; não fecha o perfil composto nem os adapters. | Só KDE/PW tem perfil real registrado; os outros três perfis não foram auditados em runtime. |
| Executar os mesmos casos de contrato/integração, isolados por profile e por sessão Wayland/X11 aplicável. | **Pendente como matriz completa.** Há cenários comuns e uma árvore de testes KDE/Wayland/PipeWire; três árvores de perfil faltam. | Não declarar Linux multiplataforma completo com base numa VM KDE/PW. |

### Identificação e seleção Linux ainda requerem estes casos

- [ ] `LIN-001/002`: probes recusados, timeout, sessão sem compositor, XWayland com DISPLAY presente, hints falsos/ausentes e compositor desconhecido.
- [ ] `LIN-003`: PulseAudio nativo identificado por server identity; `pipewire-pulse` classificado como PipeWire+compatibilidade; PipeWire nativo e grafo ativo diferenciados; ALSA/JACK disponíveis/ausentes sem iniciar daemons.
- [ ] `LIN-004`: Portal ausente, interface antiga, vários backends, `portals.conf`, owner escolhido/recusado, cancelamento/negação, FD inválido e revogação.
- [ ] `LIN-005`: PipeWire connection refused/timeout, registry vazio, node removido, formatos incompatíveis, cada memory type, server restart e tentativa limitada sem reusar FD obsoleto.
- [ ] `LIN-006/007`: `/dev` inacessível vs sem câmera; V4L2 multi-planar/busy/hotplug; Vulkan extension anunciada mas import/fence/modifier incompatível; Intel/AMD/NVIDIA/software/ausente.
- [ ] `LIN-008`: combinar os eixos e selecionar o perfil sem input manual; testar perfis KDE/GNOME × PA/PW, ambos modos de sessão quando suportados e resultados ambíguos.
- [ ] Cada relatório registra fatos, fonte de cada probe, resultado/erro, prioridade escolhida e capacidade que falta; nenhum booleano `linux_available` esconde diferenças.

## Estratégia de testes e organização

Os testes são externos ao código de produção e registrados explicitamente em `native-media-engine/tests/Cargo.toml`, conforme `native-media-engine/AGENTS.md`.

Árvore encontrada na auditoria:

```text
native-media-engine/tests/
  common/                         # contratos de capability, áudio, codec, lifecycle, frame e queue
  linux/                          # detectors, políticas e integrações Linux
    kde_wayland_pipewire/         # único perfil de runtime Linux presente hoje
  macos/                          # contratos de API, físico/opt-in, Metal, áudio, preview e codecs
  windows/                        # MF inventory/camera/codecs e WGC
```

Árvore alvo para manter perfis Linux independentes sem duplicar contratos neutros:

```text
native-media-engine/tests/
  common/
  linux/common/                   # fixtures de desktop, sessão, Portal, server e GPU
  linux/kde_pulseaudio/
  linux/kde_pipewire/
  linux/gnome_pulseaudio/
  linux/gnome_pipewire/
  macos/
  windows/
  benchmarks/                     # ou testes externos de benchmark, com harness controlado
```

A árvore alvo é planejamento: preservar os arquivos registrados atuais; quando implementar uma fatia, acrescentar caso em arquivo separado, diretório/profiling correto e entrada explícita no manifest. Testes comuns não dependem de device, serviço, `std::env` global compartilhado ou ordem concorrente. Testes físicos permanecem opt-in/`#[ignore]` com requisito e timeout. Na evidência, separar unit/contract, fixtures, build, API aberta, stream ativo, device físico, manual de sistema, E2E e benchmark.

Para cada ID, os testes devem cobrir sucesso e indisponibilidade, permissão, timeout, formato incompatível, fila cheia/underrun, stop, falha parcial e recovery aplicáveis. Builds/mocks no Mac ajudam desenvolvimento, mas não fecham Windows, GNOME, PulseAudio ou outro perfil. VMs provam somente o caminho executado na VM e não substituem GPU/device físico.

| Tipo de teste | Prova esperada | Isolamento/limite |
|---|---|---|
| Unitário | Regras puras, limites, estado e transformação determinística. | Sem SO/device; fica em `tests/common/` ou fixtures específicos do perfil. |
| Contrato/falha simulada | Adapter/core reagem a provider fake, negação, timeout, device ausente, erro e overflow. | Não declarar runtime nem hardware. |
| Integração de API | API nativa abre/negocia e aceita configuração no OS. | Dizer se abriu API, stream ou recebeu primeiro sample/frame. |
| Dispositivo físico | Captura/reprodução real e stop verificável; codec/GPU somente quando reportados como ativos. | `#[ignore]`/opt-in, autorização clara, timeout/retry limitado; registrar modelo/driver. |
| Ponta a ponta da engine | Fluxos completos pela API da engine, até a reprodução de PCM e a entrega de frames, incluindo roundtrip do codec de vídeo e stop/reabertura. | Registrar quais fontes e dispositivos foram reais. |
| Regressão | Casos fixos que reproduzem defeitos de lifecycle/permission/format, executados após a correção. | Reproduzir no mesmo OS/profile e preservar erro original. |
| Soak/estabilidade | Sessão longa, bounded memory/handles/queues, stop/reopen, troca de device e restart. | Registrar duração, carga e fluxos exercitados no ensaio. |
| Benchmark | Latência, CPU/GPU/RAM, drops/jitter e energia quando disponível. | Repetições/configuração equivalente; baseline primeiro, metas aprovadas depois. |

### Cobertura atual encontrada

- **Common:** contracts de capability, áudio, codec, lifecycle, seleção/transferência, frame e fila em `tests/common/`; contracts executados nos workspaces Mac, Fedora Linux e Windows ARM64 conforme `TEST_MATRIX.md`.
- **macOS:** inventários; captura/switch/formato/FPS e pressão de fila de câmera; mic/playback/loopback; ScreenCaptureKit picker/display/window; clocks; Metal NV12/P010/YUYV/HDR/composição; VideoToolbox encoder/decoder; preview soak. Testes físicos/permissão permanecem opt-in. Os gates físicos não concluídos estão listados em `CAM-005`, `SHR-004..005`, `AUD-008`, `QA-005..006`; o CAM-003 passou no Mac com testes físicos dedicados e evidências separadas.
- **Linux:** fixtures de runtime/compositor/audio/Portal/V4L2/Vulkan e integração no perfil KDE Wayland+PipeWire. A suíte Fedora documentada passou com 168 aprovados e 10 ignorados; os três outros perfis Linux não têm diretórios/teste de runtime próprio ainda. A cobertura de 4 perfis não está concluída.
- **Windows:** Media Foundation inventory, contrato de frame da câmera, roundtrip de software H.264 e WGC support/contracts; captura física de câmera e WGC ficam ignoradas. WASAPI não existe no adapter atual.
- **Fluxos standalone:** Mac tem roundtrip local com câmera física, loopback acústico e tela com áudio do sistema em dois ciclos. KDE/Wayland+PipeWire tem captura e recuperação exercitadas. O aceite por alvo segue em `QA-008`.
- **CI:** nenhum workflow de plataforma está registrado em `TEST_MATRIX.md`; `QA-007` permanece pendente.

## Critérios de conclusão do MVP standalone por alvo

Identificar o OS, versão, arquitetura, dispositivos e backends efetivamente exercitados. Em Linux, registrar também desktop/compositor, sessão gráfica, servidor de áudio e Portal quando usado.

1. **Foundation.** Inventariar sem iniciar streams, solicitar permissão explicitamente, selecionar o dispositivo e a rota declarados e reportar falha ou fallback. Exercitar consentimento e indisponibilidade no alvo. `FND-001..005` e `LIN-001..006`, `LIN-008` conforme aplicáveis.
2. **Áudio.** Capturar microfone e reproduzir PCM simultaneamente nos dispositivos selecionados. Entregar áudio utilizável, com formato, clock, conversão quando necessária, contadores e filas limitadas. Exercitar falha e recuperação local. `AUD-001..002`, `AUD-004`, `AUD-008`
3. **Câmera e vídeo.** Executar câmera real → processamento → encode → decode → saída de frame local em uma configuração documentada. A saída pode ser um sink diagnóstico headless ou uma superfície nativa. Registrar formatos, timestamps, aceleração efetiva e fallback. Exercitar troca e recuperação de câmera no cenário declarado. `CAM-001..003`, `VID-001..004`
4. **Tela e áudio do sistema.** Capturar monitor e janela nas modalidades suportadas da sessão declarada. Exercitar consentimento, pausa/retomada, perda da origem, encerramento e nova captura. Quando o perfil incluir áudio do sistema, entregar PCM e vídeo com timestamps alinháveis e controles locais. Registrar limitações de modalidade e o motivo. `SHR-001..005`, `AUD-003` conforme aplicáveis.
5. **Ciclo de vida.** Repetir start/stop e recuperação, incluindo falha parcial aplicável. Verificar liberação dos dispositivos, streams, filas, handles, pools, fences e superfícies usados. Abrir uma nova sessão com sucesso. `FND-004`, `QA-005`
6. **Evidência.** Executar contratos comuns, testes nativos e os fluxos completos do harness. Marcar `V` em cada requisito obrigatório do alvo, anexar a evidência e justificar cada `N/A`. `QA-001..003`, `QA-008`

Registrar o escopo antes dos testes. Plataforma ou modalidade indisponível por limitação do ambiente deve ter justificativa. Uma capacidade obrigatória ainda sem implementação permanece pendente. A declaração vale para a configuração registrada. Exemplo de escopo é **MVP standalone Linux KDE + PipeWire em Wayland**. A cobertura em outros perfis e as medições de release seguem os respectivos estágios da matriz.

## Pós-MVP e otimizações preservadas

As capacidades abaixo ampliam o suporte da engine. Os requisitos do MVP local incluem fallback observável e a prova dos caminhos GPU escolhidos pelo backend.

| ID/área | Estado conhecido | Trabalho pós-MVP |
|---|---|---|
| `VID-002`, composição Metal | Mac já importa/processa NV12, P010 e YUYV; composição sintética e algumas fontes físicas passaram. | Zero-copy universal, fences explícitas e mais fontes independentes; comprovar transferência por fronteira. |
| `LIN-005/007`, DMA-BUF | PipeWire classifica MemPtr/MemFd/DmaBuf/MemId; runtime GPU observado foi llvmpipe. | Import DMA-BUF com modifier/fence/device identity e caminho Vulkan/EGL validado em GPUs reais; manter cópia CPU fallback. |
| `VID-002`, cor/HDR | Captura física do XDR interno via ScreenCaptureKit passou em P3/PQ nos presets local e canônico; P010 PQ/HLG em BT.2020 e Display P3 passou pela seleção de attachments e tone mapping Metal→sRGB em fixtures. | Exercitar playback de conteúdo HDR conhecido e medir/inspecionar apresentação EDR visual; os presets ScreenCaptureKit testados emitem P3/PQ, enquanto HLG físico permanece sem source nesta máquina. |
| `VID-006`, efeitos | Compositor Mac aceita até nove tiles de formato conhecido. | Layouts, overlays, efeitos, consumo de energia e mais fontes locais independentes. |
| Processamento de áudio | PCM, conversão e métricas têm implementação parcial por alvo. | Avaliar mixagem de fontes locais, AEC/NR/AGC e codecs adicionais conforme o uso da engine. |
| Codec/hardware | H.264/HEVC Mac e H.264 MFT software no Windows têm evidência. | Expandir codecs/profiles e validar perfis de driver/GPU além do mínimo MVP, com fallback observável. |
| Diagnóstico/benchmark | Mac tem medições exploratórias e Linux tem métricas de stream. | Profiles adicionais, energia/Instruments, thresholds de regressão e automação depois de fixar baselines. |

## Achados da auditoria e reclassificações

A leitura estática dos crates, manifests, adapters, testes e documentos encontrou:

- `media-core` fornece contratos para frames, capabilities, métricas, codecs de vídeo, ciclo de vida e filas. `media-platform` contém os adapters por OS e `media-engine-lab` exercita a API local.
- **macOS tem a fatia local mais avançada:** AVFoundation, CoreAudio capture/playback/process tap, ScreenCaptureKit/picker, Metal import/process/compositor, VideoToolbox e preview de diagnóstico. Testes/evidências incluem formatos/FPS, 15 min preview, captura física XDR→P3/PQ, fixtures HDR PQ/HLG e encode/decode acelerado local. Permanecem os limites listados no ledger e em `KNOWN_LIMITATIONS.md`.
- **Linux tem probes e streams PipeWire/V4L2**, Portal ScreenCast e capture/playback PipeWire, porém só KDE/Wayland+PipeWire possui validação de runtime nesta VM; vídeo copia para CPU, GPU DMA-BUF não foi importada. O `libpulse-binding` é usado para probe, não prova implementação de captura/playback PulseAudio.
- **Windows tem mais que inventário:** Source Reader assíncrono e retenção IMFSample, sessões MFT H.264/HEVC e adapter Windows Graphics Capture com surfaces D3D11 estão implementados. O roundtrip ativo validado foi H.264 software com frames sintéticos; nenhum frame físico de câmera/tela nem aceleração MFT foi comprovado.
- Windows precisa de captura, playback e loopback WASAPI. Linux precisa dos streams PulseAudio nativos para os perfis com esse servidor. Linux e Windows ainda têm lacunas de processamento e aceleração, conforme os checklists por alvo.

Reclassificações aplicadas nesta normalização:

1. Antigos `[x]` de detecção/Portal sob “KDE + PulseAudio” foram reclassificados para **implementado ou fixture, execução KDE+PA pendente**. O registro live era Fedora KDE/Wayland + PipeWire, não PulseAudio nativo.
2. KDE+PipeWire tem evidência de Portal, câmera e áudio em runtime. A VM exerceu `llvmpipe`, cópia CPU e fluxos locais isolados.
3. Captura, preview e codecs macOS mantêm o resultado das provas locais. Permissões, ciclo de vida e formatos adicionais seguem nos critérios correspondentes.
4. Windows MF/WGC não é tratado como completamente pendente: a implementação e os testes sintéticos/probes são preservados como `I`/`P`; hardware runtime e captura real continuam sem validação.
5. HLG/PQ sintético continua distinto da captura HDR física: ScreenCaptureKit→Metal passou com P3/PQ nos dois presets do XDR; HLG físico, playback de conteúdo HDR conhecido e avaliação visual EDR continuam sem execução.

## Rastreabilidade do checklist anterior

A tabela localiza os IDs standalone e as respectivas evidências históricas. Resultados numéricos, datas, comandos e JSONs continuam nas fontes indicadas.

| Seção anterior | Novos IDs / seção destino | Fonte histórica preservada |
|---|---|---|
| macOS — descoberta, sessão, permissões | `FND-001..005`; ledger MAC | `TEST_MATRIX.md` — capability discovery e estado TCC. |
| macOS — câmera, importação, preview; modos/FPS; switch, fila e cleanup | `CAM-001..006`, `VID-001..002`, `VID-006`; ledger MAC | `tests/macos/`, `evidence/macos/camera-modes-fps-recovery/`, `preview-window-lifecycle/`, `camera-yuyv-benchmark/`, `camera-yuyv-continuous-composition-benchmark/`. |
| macOS — captura de display, janela e picker | `SHR-001..004`; ledger MAC | `tests/macos/screen_*`, `screen_content_picker*`, `evidence/macos/screen-picker-*/`. |
| macOS — microfone, playback, system audio e clocks | `AUD-001..004`, `AUD-006`, `AUD-008`, `SHR-005`; checklist MAC | `tests/macos/audio_*`, `system_audio_capture.rs`, `media_clock_synchronization.rs`, evidências correspondentes. |
| macOS — GPU, composição, VideoToolbox e HDR | `CAM-006`, `VID-001..004`, `VID-006`, `QA-006`; ledger MAC | `tests/macos/*metal*`, `p010_*`, `color_metadata.rs`, `video_toolbox_*`, `NATIVE_RENDERING.md`, `PERFORMANCE_BASELINE.md`. |
| macOS — qualidade e pendências físicas | `FND-004`, `QA-001..003`, `QA-005..008` | [TEST_MATRIX.md](TEST_MATRIX.md), [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md) e evidências de cada execução. |
| Linux KDE + PulseAudio | `FND-*`, `LIN-*`, `AUD-*`, `CAM-*`, `VID-*`, `SHR-*`, `QA-*` do ledger KDE PA | Fixtures `tests/linux/` e evidência KDE/PW preservadas, sem apropriar runtime para Pulse. |
| Linux KDE + PipeWire | mesmos IDs, ledger KDE PW | `tests/linux/kde_wayland_pipewire/`, execução Fedora 45 em `TEST_MATRIX.md` e evidências/saídas registradas. |
| Linux GNOME + PulseAudio | mesmos IDs, ledger GNOME PA | Requisitos anteriores preservados; runtime ainda sem evidência. |
| Linux GNOME + PipeWire | mesmos IDs, ledger GNOME PW | Requisitos anteriores preservados; implementação compartilhada não conta como runtime GNOME. |
| Windows APIs, adapters e testes | `FND-*`, `CAM-*`, `VID-*`, `SHR-*`, `QA-*` do ledger WIN | `tests/windows/`, `PLATFORM_CAPABILITIES.md`, `README.md` e `TEST_MATRIX.md`. |
| Contratos comuns, conclusão standalone e CI | `QA-001..003`, `QA-005..008` | `tests/common/` e cobertura registrada em [TEST_MATRIX.md](TEST_MATRIX.md). |

## Atualização futura do checklist

1. Antes de editar estado, verificar o código e a entrada de teste no manifest, não confiar no texto anterior deste arquivo.
2. Implementar só a fatia autorizada no adapter dono; conservar contratos neutros e isolation rule de `native-media-engine/AGENTS.md`.
3. Atualizar primeiro o ID atômico no ledger do OS/perfil que executou; uma execução Linux atualiza apenas o perfil observado.
4. Registrar comando, OS/distro/versão, arquitetura, sessão, compositor, servidor de áudio, Portal, device/GPU/driver e nível de evidência em `TEST_MATRIX.md`/JSON.
5. Atualizar a matriz resumida a partir dos checklists por alvo. Registrar mudanças nas limitações da engine em [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md).
6. Não marcar `V` com build, mock, inventário, API anunciada ou fixture quando o aceite requer stream/hardware. Preservar test skip e bloqueador real como estado explícito.
7. Medição exploratória é evidência de execução, não meta de performance; primeiro fixar baseline, depois aprovar e versionar target.

## Pendências observadas nos alvos

### Estado da aceleração, cópias e caminhos GPU

- **macOS — parcial para o objetivo estrito:** AVFoundation NV12→VideoToolbox H.264 passou sem compute nem conversão: seis superfícies IOSurface nativas produziram seis pacotes no encoder de hardware; a reexecução com a C920 está em [`run-06`](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-06.json), com resultado anterior em [`run-04`](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-04.json). A rota que exige transformação passou com a C920 externa: Metal escreveu seis frames no pool IOSurface da própria sessão VideoToolbox, sem readback CPU ([`run-05`](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-05.json); execução anterior em [`run-03`](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-03.json)). Import Metal de câmera e ScreenCaptureKit e encode/decode H.264/HEVC permanecem cobertos pelas provas anteriores ([`run-01`](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-01.json)). O adapter não expõe flatten de packet nem readback para Vec: diagnósticos Metal usam MTLBuffer compartilhado e reportam zero bytes copiados. Transferências internas de frameworks/drivers ainda não foram provadas; conversão/composição escreve uma nova surface final porque transforma pixels.
- **Linux — não atende ainda:** V4L2 `next_owned_frame` e PipeWire `copy_pipewire_video_frame` copiam pixels para armazenamento CPU e contam bytes; Portal só classifica `DmaBuf`, sem import Vulkan/EGL, fence, modifier ou device matching. Ver o mapa estático em `NATIVE_RENDERING.md`.
- **Windows — parcial, sem prova ponta a ponta:** captura MF pode reter `IMFSample` com D3D11 e o encoder MFT aceita esse sample nativo após validar LUID; WGC retém `ID3D11Texture2D`. Porém saída encode→packet e packet→decoder fazem cópias via `copy_sample_buffers`/buffer MF, e ainda faltam integração do pipeline GPU, profiling e teste físico câmera→encoder HW. Ver o mapa estático em `NATIVE_RENDERING.md`.
- **Zero-copy ponta a ponta:** objetivo de otimização. A prova distingue alias/importação, transformação GPU, cópia CPU, readback e transferências internas por caminho e adapter.

### Pendências de validação por alvo

- Windows precisa de WASAPI. Os dois perfis Linux PulseAudio precisam dos streams nativos e de ensaios próprios. Hoje o runtime Linux registrado é KDE + Wayland + PipeWire.
- A VM Linux usada tem `llvmpipe`. Os codecs e o caminho GPU/DMA-BUF seguem pendentes no perfil exercitado. Windows precisa de captura física Source Reader/WGC e prova de hardware MFT para anunciar aceleração.
- O CAM-003 do Mac foi validado com C920: IOKit detectou a remoção USB durante captura, `DeviceDisconnected` encerrou o stream, o ID ausente foi recusado e, após reconectar, a captura voltou a entregar frames. A falha pós-lease também restaurou modo/FPS e reabriu a câmera com frames nativos. A execução integrada adicional que combina hotplug e lease ativa aguarda evento físico; o ramo exclusivo `DeviceBusy` não ocorreu porque AVFoundation permitiu concorrência. Hotplug físico de monitor segue sem validação. Captura HDR P3/PQ pelo ScreenCaptureKit no XDR interno passou; playback de conteúdo HDR conhecido e avaliação visual/luminosa EDR continuam sem execução.
- O aceite completo pela API local continua aberto em `QA-008` por alvo. CI e limites numéricos aprovados seguem como trabalho de release.
