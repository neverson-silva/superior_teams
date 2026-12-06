# Native Media Engine — checklist de plataforma V2

**Foco atual:** Linux KDE + PipeWire em Wayland/XWayland. O alvo avaliado nesta execução é Fedora 45 x86_64.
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
| [KDE + PipeWire](#linux-kde--pipewire-kde-pw) | Implementação parcial; câmera→Vulkan compute→H.264 software→decode, Portal, áudio e preview exercitados | [run-57](evidence/linux/kde_wayland_pipewire/2026-12-05/run-57.json): 30/30 frames reais passaram pelo Vulkan compute da MX450 e OpenH264 encode/decode. A sonda detalhada mostra `ERROR_FORMAT_NOT_SUPPORTED` ao importar o DMA-BUF YUYV nas duas GPUs; row-pack, upload e readback foram contados, então não é zero-copy de ponta a ponta. A MX450 está funcional para Vulkan compute, mas a matriz oficial lista zero NVENC nela; nenhum device deste host anuncia Vulkan Video H.264. A tentativa inicial combinada ficou inativa ([run-58](evidence/linux/kde_wayland_pipewire/2026-12-05/run-58.json)); o soak ativo run-59 revelou timestamp Portal congelado. Após fallback para `CLOCK_MONOTONIC`, o diagnóstico A/V de 30 s passou com skew máximo de 233 ms, sem drops e sem threads de captura persistentes ([run-60](evidence/linux/kde_wayland_pipewire/2026-12-05/run-60.json)). O soak corrigido de 15 min passou com 32.929 frames, 21.161 blocos de áudio e skew máximo de 221 ms ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). Consentimento/captura Camera Portal, runner hospedado de CI e hotplug físico externo seguem pendentes. Perfil permanece parcial. |
| [KDE + PulseAudio](#linux-kde--pulseaudio-kde-pa) | Validação no perfil pendente | Existem rotas de câmera e Portal. Faltam streams PulseAudio nativos e execução dos fluxos completos nessa combinação. |
| [GNOME + PipeWire](#linux-gnome--pipewire-gnome-pw) | Validação no perfil pendente | Existem adapters PipeWire reutilizáveis. Faltam execução em GNOME/Mutter com o Portal correspondente e evidência de câmera, áudio e tela nessa combinação. |
| [GNOME + PulseAudio](#linux-gnome--pulseaudio-gnome-pa) | Validação no perfil pendente | Faltam streams PulseAudio nativos e execução em GNOME/Mutter com o Portal correspondente. |

### A fechar no mínimo de cada perfil Linux

- [ ] Identificar em runtime a sessão gráfica, o servidor de áudio e a rota de captura do perfil declarado. Exercitar consentimento, ausência de dispositivo e recuperação. `FND-001..005`, `LIN-001..006`, `LIN-008` conforme aplicáveis.
- [ ] Validar microfone utilizável e reprodução simultânea no backend do perfil, com endpoints, formato, clocks e recuperação. Nos perfis PulseAudio, implementar e exercitar os streams nativos. `AUD-001..004`, `AUD-008`
- [ ] Completar o roundtrip local com câmera real e validar captura de monitor e janela na sessão declarada, com áudio do sistema quando incluído. Registrar a rota de processamento efetivamente usada. `CAM-001..003`, `VID-001..004`, `SHR-001..005`
- [ ] Executar a suíte própria e os fluxos completos pelo laboratório, com repetição, recuperação e reabertura no perfil declarado. `QA-001..003`, `QA-005`, `QA-008`

## Evidência da reorganização hexagonal

A [arquitetura](ARCHITECTURE.md) descreve os Application Services coesos, seus ports, os adapters e a composition root. A camada `media-application` não usa Use Case per Operation: as operações já existentes são métodos de `DeviceService`, `PermissionService`, `DiagnosticsService`, `AudioService`, `CameraService`, `VideoService` e `ScreenSharingService`; lifecycle permanece no objeto `ManagedMediaSession`. A matriz preserva a evidência histórica e aplica os critérios standalone desta versão. O foco de implementação e validação desta rodada é KDE + PipeWire em Wayland/XWayland; a execução não transfere evidência para os demais perfis. Modelos Linux executados em outro OS só comprovam política testada com fixtures. Os caminhos existentes de áudio PipeWire e a detecção do servidor Pulse continuam capacidades distintas.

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
| Preview nativo (`CAM-004`) | `T` | `V` | `T` | `P` | `T` | `T` |
| Encode de vídeo (`VID-003`) | `I` | `V` | `T` | `P` | `T` | `T` |
| Decode de vídeo (`VID-004`) | `I` | `V` | `T` | `P` | `T` | `T` |
| Captura de monitor (`SHR-001..002`, `SHR-004`) | `I` | `P` | `I` | `P` | `I` | `I` |
| Captura de janela (`SHR-001`, `SHR-003..004`) | `I` | `P` | `I` | `I` | `I` | `I` |
| Tela com áudio do sistema (`SHR-005`) | `T` | `P` | `T` | `P` | `T` | `I` |
| Composição de fontes locais (`VID-006`) | `T` | `P` | `T` | `P` | `T` | `T` |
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
| `LIN-005` | 0/3/5 · P0 quando a rota usar PipeWire · `LIN-003` para áudio e `LIN-004` para captura via Portal | Identificar o grafo ativo, negociar formato e tipo de memória disponíveis e exercitar recuperação de node removido ou restart dentro do consentimento. | PipeWire 1.6.12 e seus nodes foram sondados; streams negociaram áudio F32, vídeo YUYV, MemFd e DMA-BUF. A evidência histórica `run-01` importou DMA-BUF no NVK; no driver atual, o formato/modifier da câmera é recusado por Intel e NVIDIA. Vulkan compute por upload CPU foi validado em frames reais. Recovery de microfone e nova sessão Portal após restart passaram. O adapter de câmera PipeWire agora reconecta uma vez após interrupção de stream ativo e preserva o alvo por nome; os caminhos de startup, remote com permissão restrita e ID numérico falham sem retry. Os contratos passaram ([run-56](evidence/linux/kde_wayland_pipewire/2026-12-05/run-56.json)); remoção/recriação física de node ainda não foi exercitada. |
| `LIN-006` | 0/2 · P0 · `FND-003` | Quando o alvo usar V4L2, distinguir nó indisponível, ocupado e removido. Negociar o modo single-planar ou multi-planar disponível e reportar cópias/fallback. | `/dev/video0` abriu por single-planar MMAP e entregou frames YUYV 1280×720 com `cpu_copy_bytes=0`; 8 DMA-BUFs foram exportados. Só single-planar está disponível. O retry após `DeviceDisconnected` foi exercitado com falha injetada e reabriu o mesmo driver/card/bus ([run-29](evidence/linux/kde_wayland_pipewire/2026-12-05/run-29.json)); busy, remoção física e hotplug seguem pendentes. |
| `LIN-007` | 0/2/5 · P1 · `FND-001` | Inventariar GPU/vendor/API/driver; testar import de formato/modifier e sincronização por device; distinguir software renderer de hardware ativo; validar fallback por incapacidade real. | Intel Iris Xe, NVIDIA MX450/driver proprietário e llvmpipe foram enumerados. O import direto DMA-BUF da câmera falha para o formato/modifier negociado nas GPUs físicas atuais. Vulkan compute e apresentação foram exercitados no NVIDIA MX450. O fallback automático H.264 software foi testado após ocultar o ICD Vulkan somente no processo. Extensões Vulkan Video não foram anunciadas, e FFmpeg confirmou que o encoder `h264_vulkan` não abre sem `VK_KHR_video_encode_queue` em NVIDIA nem Intel ([run-27](evidence/linux/kde_wayland_pipewire/2026-12-05/run-27.json)); fences e outros formats/modifiers continuam pendentes. |
| `LIN-008` | 0 · P0 · `LIN-001..006` aplicáveis | Identificar automaticamente o perfil em execução por fontes independentes e explicar a rota escolhida. Híbridos/ambíguos geram estado explícito. Comprovar a seleção no perfil declarado. | `select_linux_media_profile` combina probes live de compositor, sessão e servidor de áudio, classifica KDE/GNOME × PipeWire/PulseAudio, trata `pipewire-pulse` como PipeWire e recusa hints contraditórios. Fixtures cobrem os quatro pares; KDE + PipeWire foi selecionado no host real ([run-24](evidence/linux/kde_wayland_pipewire/2026-12-05/run-24.json)). Os outros três perfis ainda não foram exercitados em runtime. |

### Audio Engine

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `AUD-001` | 1 · P0 · `FND-002..004` | Capturar microfone em dispositivo selecionado; entregar blocos bounded com sample rate, canais, sequência e timestamp; stop/restart e permissão verificáveis. | macOS `media-platform/src/macos/audio/{capture.rs}`; Linux `linux/audio_capture.rs` (PipeWire); Windows sem adapter de áudio. Testes Mac `audio_capture_lifecycle.rs`, `audio_acoustic_loopback.rs`; Linux `kde_wayland_pipewire/pipewire_audio_capture.rs`. |
| `AUD-002` | 1 · P0 · `FND-003..004` | Reproduzir PCM fornecido pelo consumidor por um endpoint selecionado, inclusive com mic ativo. Exercitar fila limitada, underflow explícito e mute/stop seguros. | macOS `macos/audio/playback.rs`, Linux `linux/audio_playback.rs` (PipeWire). Testes `audio_playback_lifecycle.rs` e `pipewire_audio_playback.rs`. Windows sem adapter. |
| `AUD-003` | 3 · P0 quando incluído · `FND-002` | Capturar PCM do sistema com fonte e consentimento observáveis. Exercitar stop e revogação. Sincronização com tela em `SHR-005`. | macOS `macos/audio/system_capture.rs` com tela + tap exercitados. Linux PipeWire capturou simultaneamente tela Portal e sink monitor por 3 s, com fonte selecionada e contadores de PTS ([run-02.json](evidence/linux/kde_wayland_pipewire/2026-12-05/run-02.json)); permissão negativa e soak continuam pendentes. Windows sem WASAPI loopback. |
| `AUD-004` | 1 · P0 · `AUD-001..002` | Negociar e reportar formato, taxa e canais; conversões e resampling explícitos; limitar pools e medir conversão; não assumir que todo dispositivo entrega F32 igual. | Core `media-core/src/audio.rs` expõe `AudioFormatConverter`, com resampling linear e conversão de canais em buffer limitado fornecido pelo chamador, sem alocação na função. Testes comuns `audio_contracts.rs`; teste físico Mac mediu o caso 48 kHz estéreo→44,1 kHz estéreo em 68 blocos por ciclo. Linux PipeWire já entrega F32; Windows não tem adapter de áudio. |
| `AUD-006` | 6 · P2 · `AUD-001..002`, `AUD-008` | Para cenários que exigem AEC, usar referência alinhada ao playout e medir redução de eco e qualidade de voz. Avaliar NR e AGC separadamente. | AEC/NR/AGC pendentes. O áudio simultâneo do MVP pode ser validado com fones ou outro roteamento controlado. |
| `AUD-008` | 1/4 · P0 · `AUD-001..002`, `AUD-004` | Preservar ou normalizar clocks. Publicar skew, jitter, latência observada e underrun/overrun. Exercitar repetição e restart locais com filas limitadas e sem desvio progressivo no ensaio. | `media-core/src/clock.rs` define `SystemMonotonic`, `StreamPresentation(stream_id)` e `Unknown`, e `AvSyncMonitor` mantém métricas agregadas de memória constante de skew, jitter, média e regressões. O `ScreenCapturePort` Linux contínuo já conecta Portal a `ManagedScreenAudioCapture`; PipeWire Audio e PipeWire Video/Source convertem `pw_time.now - delay` quando o graph clock é atual; Portal também faz essa conversão, mas detecta o snapshot congelado observado em run-59 e usa `CLOCK_MONOTONIC - delay` como fallback, mantendo o domínio compartilhado. PTS continua como fallback quando não há graph time válido. O lab oferece `screen-capture --continuous --system-audio` e o monitor registra pares, jitter, skew, domínios incompatíveis e regressões. A antiga medição run-02 subtraiu PTS de tela e graph clock de áudio sem provar origem comum (2,730 ms mediana/6,604 ms máximo), portanto não é evidência de sync. O soak ativo run-59 identificou que `pw_time.now` da stream Portal pode congelar apesar de novos buffers. Portal agora rejeita graph time distante de `CLOCK_MONOTONIC`, usa esse relógio com delay PipeWire normalizado e publica contadores de fallback; áudio e PipeWire Video/Source compartilham o mesmo domínio. O diagnóstico A/V de 30 s passou com skew médio de 21 ms, máximo de 233 ms e sem regressão ([run-60](evidence/linux/kde_wayland_pipewire/2026-12-05/run-60.json)); o soak corrigido de 15 min passou com skew máximo de 221 ms ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). Correção de drift entre devices independentes, latência A/V ponta a ponta e restart/reconsent do modo contínuo seguem pendentes. No Mac, `media_clock_synchronization.rs` mediu 10 s/200 amostras, mediana 36 ms, p95 63 ms e drift −49 ms. Restart/soak de microfone passou; o soak combinado Portal+áudio passou ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)); troca de endpoint continua pendente; o soak passivo de sink monitor passou em run-49.|

### Camera Engine

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `CAM-001` | 0/2 · P0 · `FND-002..003` | Enumerar câmera por ID estável, ler e pedir permissão explicitamente, selecionar sem fallback silencioso e distinguir ausência/denial. | macOS `macos/camera.rs`; Linux `linux/v4l2_capture.rs`; Windows `windows/media_foundation/camera_capture.rs`. Testes Mac inventory/lifecycle, Linux V4L2, Windows MF inventory/camera. |
| `CAM-002` | 2 · P0 · `CAM-001` | Iniciar captura nativa e negociar resolução, FPS e pixel format; entregar metadata real e restaurar estado anterior ou falhar claramente. | macOS AVFoundation cobriu 120 capturas de modos/FPS em três dispositivos: C920 e câmera integrada entregaram os modos solicitados; a Iriun ficou limitada pela fonte virtual (1280×720, cerca de 0,81 FPS). Linux V4L2 enumera tamanhos/intervalos, aceita pedido de resolução/FPS/pixel format, informa o modo real e restaura formato/intervalo depois que a última lease MMAP é liberada. A câmera integrada passou 1280×720 YUYV 10 FPS → 640×480 YUYV 30 FPS → restauração do modo original; falta validar outras câmeras e PipeWire Video/Source ([run-39](evidence/linux/kde_wayland_pipewire/2026-12-05/run-39.json)). Windows Source Reader implementado, stream físico não iniciado. Ver camera_modes_fps_and_recovery.rs e os testes por plataforma. |
| `CAM-003` | 2/5 · P0 · `CAM-002` | Trocar câmera e exercitar falha parcial, limpeza e redescoberta. Com câmera removível, testar desconexão e reabertura. Registrar o comportamento de acesso concorrente oferecido pelo backend. | **macOS validado** por testes físicos dedicados: troca de câmeras; ID ausente sem fallback; concorrência de captura; USB unplug com `DeviceDisconnected` e remoção do inventário; redescoberta/reabertura após reconectar; cleanup após pressão de fila; falha injetada após lease de modo alternativo com restauração de formato/FPS e dois frames após reabrir. A repetição adicional que combina USB hotplug e lease ativa está compilada, mas ainda aguarda evento físico; o ramo exclusivo `DeviceBusy` não ocorreu porque AVFoundation permitiu concorrência com Photo Booth. Linux passou cinco ciclos limpos de stop/reabertura da câmera interna ([run-20](evidence/linux/kde_wayland_pipewire/2026-12-05/run-20.json)) e um retry de `DeviceDisconnected` injetado que reabriu a mesma identidade V4L2 ([run-29](evidence/linux/kde_wayland_pipewire/2026-12-05/run-29.json)); remoção física/hotplug seguem pendentes; o adapter PipeWire Video/Source tem retry limitado pós-interrupção com testes de política aprovados, mas sem ensaio físico ([run-56](evidence/linux/kde_wayland_pipewire/2026-12-05/run-56.json)). Windows stream físico pendente. Ver `TEST_MATRIX.md` e evidências em `evidence/macos/camera-usb-hotplug/` e `evidence/macos/camera-partial-startup-cleanup/`. |
| `CAM-004` | 2 · P1 · `CAM-002` | Preview diagnóstico nativo com resize, HiDPI, oclusão e fechamento, preservando funcionamento headless. | Mac AppKit/CAMetalLayer e `tests/macos/preview_window_lifecycle.rs`. Linux tem janela Wayland Vulkan NV12→sRGB; resize/escala foram parcialmente exercitados e o preview passou soak de 15 min sem drops, com evidência em `evidence/linux/kde_wayland_pipewire/2026-12-05/run-07.json` e `run-13.json`. Confirmação de fullscreen/minimização, oclusão, fechamento e baseline ainda faltam. Presenter Windows segue pendente. |
| `CAM-005` | 2 · P1 · `CAM-002` | Reportar timestamps, orientação/espelhamento e colorimetria reais; preservar ownership/lifetime; validar frames após mudança de formato/dispositivo. | Mac `macos/{camera.rs,core_video.rs,clock.rs}`; Linux PipeWire/V4L2; Windows `camera_capture.rs`. Linux V4L2 agora propaga campos de cor retornados pelo driver e marca timestamps `V4L2_BUF_FLAG_TIMESTAMP_MONOTONIC` como `SystemMonotonic`; a câmera integrada reportou BT.709/BT.601 limitado no ensaio ([run-39](evidence/linux/kde_wayland_pipewire/2026-12-05/run-39.json)). Timestamps fallback permanecem `Unknown`; orientação e PipeWire Video/Source seguem pendentes. Testes Mac `media_clock_synchronization.rs`, `color_metadata.rs`. |
| `CAM-006` | 2 · P1 · `VID-002..003` | Na rota acelerada anunciada, encadear superfície da câmera ao processador/encoder, reter a referência até o consumidor terminar e medir cópias/readback. | Mac AVFoundation→Metal→VideoToolbox passou localmente. Windows preserva IMFSample/D3D identity, com pipeline GPU ainda sem prova. Linux completou câmera→upload→Vulkan compute→readback→H.264 OpenH264→decode com cinco frames reais; cada cópia foi contada. DMA-BUF direto falha; adapters FFmpeg NVENC/VA-API existem, mas este host não abriu sessão acelerada. Ver [run-03](evidence/linux/kde_wayland_pipewire/2026-12-05/run-03.json). |

### Video Engine

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `VID-001` | 2/5 · P0 · `CAM-002` | Pools/filas limitados, pacing e drop policy explícita, metadata/clock por frame, contagem de drops/backpressure e liberação fora de callbacks realtime. | Core `frame.rs`, `video_queue.rs`, `metrics.rs`; adapters Mac/Linux/Windows. Testes `tests/common/{video_frame_contracts.rs,video_queue_contracts.rs}` e pipelines por OS. |
| `VID-002` | 2/6 · P0 · `VID-001` | Processar o formato mínimo do alvo. Usar surfaces nativas em GPU quando compatíveis e reportar rota, conversão, sincronização e cópias. A rota CPU documentada pode atender o mínimo onde for a compatível. | Mac Metal `macos/{metal_import.rs,metal_process.rs}` exercitado. Linux Vulkan compute YUYV→NV12 e preview WGPU de NV12 foram exercitados com câmera física; upload, row-pack, readback e upload de textura são contados. Import DMA-BUF direto e fences permanecem abertos. Windows D3D11 em WGC/MF com processamento ainda não foi validado. |
| `VID-003` | 2 · P0 · `VID-001..002` | Codificar frames reais numa configuração documentada do codec escolhido para o alvo. Confirmar backend efetivo, reportar fallback, limitar saída e testar falha/reconfiguração aplicável. | Mac `macos/video_toolbox.rs` com H.264/HEVC por hardware confirmado no M4. Windows `codec_sessions.rs` com roundtrip MFT H.264 sintético em software. Linux completou encode H.264 OpenH264 de frames V4L2 reais depois do Vulkan compute. Adapters FFmpeg NVENC, VA-API e Vulkan Video (`h264_vulkan`) estão integrados; `PreferHardware` abre sessão por probe e usa fallback explícito quando falha. Nesta máquina, NVENC retorna `unsupported device`, Intel VA-API não anuncia H.264 encode e os dois devices físicos não anunciam `VK_KHR_video_encode_queue` ([run-52](evidence/linux/kde_wayland_pipewire/2026-12-05/run-52.json)). |
| `VID-004` | 2 · P0 · `VID-003` | Decodificar pacotes do roundtrip local e entregar frames válidos com formato, timestamps e liberação observáveis. Confirmar aceleração quando usada ou identificar fallback. | Mac `macos/video_toolbox_decoder.rs` H.264/HEVC por hardware. Windows validou MFT H.264 software com entrada sintética. Linux H.264 OpenH264 decodificou cinco frames NV12 do roundtrip de câmera real. O adapter FFmpeg tenta NVDEC, Vulkan Video via `-hwaccel vulkan` e VA-API, e seleciona fallback explícito. Este FFmpeg não traz decoder H.264 nativo/CUVID, então nenhum decoder hardware pôde ser exercitado ([run-52](evidence/linux/kde_wayland_pipewire/2026-12-05/run-52.json)). |
| `VID-006` | 2/6 · P1 · `VID-002` | Compor fontes locais independentes, com formato, sincronização e liberação das superfícies verificáveis. | Mac `metal_process.rs` aceita até nove tiles de formatos conhecidos. Linux `LinuxVulkanVideoProcessor::compose_video` compõe 1–9 fontes NV12 por compute Vulkan, aspect-fit, limite de desvio de timestamp de 50 ms e retenção dos frames até o readback; recusa fontes com clock desconhecido ou incompatível, preservando o domínio no resultado; a validação da regra passou sem GPU ([run-33](evidence/linux/kde_wayland_pipewire/2026-12-05/run-33.json)); o ensaio no MX450 verificou cores e métricas de cópia com duas fontes sintéticas. Fontes físicas independentes sincronizadas, importação GPU e compositor Windows seguem pendentes. |

### Captura de tela, janela e áudio do sistema

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `SHR-001` | 0/3 · P0 · `FND-002` | Enumerar/select monitor, window ou app conforme OS; consentimento, cancelamento, permissão/revogação e ID do alvo observáveis; não selecionar sem consentimento. | Mac ScreenCaptureKit/AppKit picker; Linux Portal; Windows WGC monitor/window API. Tests Mac `screen_content_picker.rs`, Linux `portal_screen_capture.rs`, Windows `graphics_capture.rs`. |
| `SHR-002` | 3 · P0 · `SHR-001` | Capturar monitor real em frames limitados, preservar timestamps/surface e parar/recuperar; validar escala/resolução e bloqueio/tela indisponível. | Mac ScreenCaptureKit real→Metal; KDE/PW Portal real em PipeWire MemFd, com frame nativo mapeado e `cpu_copy_bytes=0`; WGC Windows implementado, sem frame real. Captura retomável, resize e bloqueio ainda não validados em KDE/PW. |
| `SHR-003` | 3 · P0 · `SHR-001` | Capturar janela/app permitidos e entregar frame do source/alvo real; lifecycle ao fechar/ocultar/mover é critério de `SHR-004`. | Mac `screen_capture.rs`/AppKit harness validado para window e app; Linux Portal `--window-only` retornou `Window` e entregou três frames 1920×1034 via MemFd ([run-21](evidence/linux/kde_wayland_pipewire/2026-12-05/run-21.json)); a CLI não recebe título humano, mas imprime IDs opacos e geometria quando disponíveis; essa saída nova ainda aguarda validação live após timeout do seletor ([run-31](evidence/linux/kde_wayland_pipewire/2026-12-05/run-31.json)). Lifecycle de janela Linux e WGC Windows ainda aguardam validação. |
| `SHR-004` | 3/4 · P0 · `SHR-002` e `SHR-003` quando aplicável | Exercitar pausa/retomada, fechamento ou perda da origem e reabertura. Validar mudanças de escala e resolução que afetam os fluxos declarados. Cursor e cobertura ampliada de modos entram no hardening. | Mac passou resize, HiDPI 1×↔2×, oclusão, mudança entre monitores e pause/resume. Linux agora implementa `ScreenCapturePausePort` sobre o estado ativo PipeWire e reporta `stream_paused`; também devolve leases dos frames ao stream durante a captura. O teste Portal ao vivo cobre reuso de buffers e pausa/retomada, mas segue ignorado até uma seleção no picker ([run-38](evidence/linux/kde_wayland_pipewire/2026-12-05/run-38.json)). Perda/fechamento de origem segue sem prova física; hotplug externo fica pendente por acordo. WGC trata Closed/frame pool e aguarda execução real. [Evidência Mac](evidence/macos/screen-capture-pause-resume/2026-12-03/run-01.json) |
| `SHR-005` | 3 · P0 quando incluído · `AUD-003`, `AUD-008`, `SHR-002` | Entregar frames da tela e PCM do sistema na mesma sessão local, com fontes consentidas, timestamps alinháveis e controle independente da faixa de áudio. Provar encerramento e reinício da sessão. | Mac `start_capture_with_system_audio` gerencia ScreenCaptureKit + CoreAudio process tap, com clocks/restart exercitados e controles de áudio/consentimento parciais. Linux agora inicia sessão contínua via Portal `ScreenCapturePort` e pode combiná-la com monitor PipeWire em `ManagedScreenAudioCapture`; o lab tem modo contínuo para essa rota. Timestamps do graph clock são normalizados com delay de captura, mas a nova sessão e os pares A/V ainda não passaram em captura física: os seletores Portal desta rodada expiraram sem seleção. Restart/reconsent, soak e latência ponta a ponta permanecem pendentes. Windows WASAPI ausente.|

### Testes, confiabilidade e desempenho

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `QA-001` | 0 · P0 · `FND-*` | Executar contratos comuns no alvo. Cobrir sucesso, limites, permissão, timeout, overflow, stop, erro e recuperação. | `tests/common/` e `tests/Cargo.toml`. |
| `QA-002` | 4 · P0 | Validar streams e dispositivos físicos relevantes do perfil. Registrar se cada resultado veio de build, probe, fixture, stream real ou hardware ativo. | `tests/{macos,linux,windows}/` e [TEST_MATRIX.md](TEST_MATRIX.md). |
| `QA-003` | 0/4 · P0 Linux · requisitos `LIN-*` aplicáveis | Executar suíte da combinação desktop, sessão gráfica e servidor de áudio declarada. Registrar evidência independente a cada combinação adicionada. | A suíte `superiorteams-media-engine-tests` passou em Fedora 45 x86_64 KDE/Wayland/XWayland + PipeWire; captura física de câmera, áudio e tela foi executada separadamente. Os outros três perfis aguardam execuções próprias. |
| `QA-005` | 4/5 · P0 · `FND-004` | No MVP, repetir os fluxos aplicáveis, exercitar recuperação e verificar se sessões, dispositivos, filas e superfícies encerram e reabrem. Para hardening, executar soak com duração e carga documentadas. | Preview Mac de 15 min e ciclos de captura/playback. Neste host KDE/PW, o preview de câmera Vulkan passou 15 min sem drops, com RSS/descritores estáveis nas três amostras ([run-13](evidence/linux/kde_wayland_pipewire/2026-12-05/run-13.json)); streams de câmera, tela e áudio encerraram e as leases exercitadas foram liberadas; o worker Portal agora devolve leases de vídeo durante a sessão, mas a repetição live ficou pendente por falta de seleção no picker. Captura de microfone e Portal recuperaram após restart do PipeWire. Recovery após perda do source de câmera, hotplug físico externo não foi testado por falta de equipamento, troca de endpoint e soak combinado Portal+áudio ainda pendem; os soaks de microfone e sink passaram por 15 min ([run-22](evidence/linux/kde_wayland_pipewire/2026-12-05/run-22.json)). |
| `QA-006` | 5 · P1 · `QA-002`, `QA-008` | Medir baseline de latência local, skew A/V, CPU/GPU/RAM, drops/jitter e tempo de recuperação por alvo. Publicar configuração e artefatos para aprovar limites de release. | [PERFORMANCE_BASELINE.md](PERFORMANCE_BASELINE.md) tem medições Mac e métricas KDE/PW. Limites de release em aberto. |
| `QA-007` | 5 · P1 · `QA-001..003`, `QA-005`, `QA-008` | Executar regressão automatizada nos alvos de release. Registrar execuções físicas/manuais separadamente quando dependem de dispositivos ou consentimento. | A matriz de testes registra execuções locais e lacunas de CI. |
| `QA-008` | 4 · P0 · `QA-001..002`, `QA-005` | Validar fluxos mínimos de áudio, vídeo e tela pela API pública ou pelo lab, com entrada e saída observáveis, configuração do alvo e repetição após stop. | KDE/PW comprovou câmera→Vulkan compute→H.264 software→decode, fallback CPU e preview Vulkan pela janela Wayland. Tela e monitor de sink foram capturados juntos com PTS comparáveis, e Portal recuperou após restart do PipeWire. A captura Portal de janela entregou três frames ([run-21](evidence/linux/kde_wayland_pipewire/2026-12-05/run-21.json)); permissões negativas e recovery após perda do source de câmera seguem pendentes. |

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

Este ledger registra as provas do macOS associadas à D-019. Evidência física cobre o MacBook Pro Apple M4 e os devices disponíveis; os estados abaixo não generalizam para outros modelos, versões, permissões ou displays.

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
| Detecção Linux | `LIN-001..007=I`; `LIN-008=I` | Modelos identificam compositor, sessão, Portal, servidores, V4L2 e GPU; execução KDE+PipeWire não transfere evidência ao perfil Pulse. O seletor composto existe; execução real KDE+PulseAudio segue pendente. |
| Áudio | `AUD-001..004=T`; `AUD-006=T`; `AUD-008=T` | Não há adapter de captura/reprodução PulseAudio; teste de protocolo/servidor não substitui streams de entrada/saída. |
| Câmera | `CAM-001=I`; `CAM-002=I`; `CAM-003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=T` | V4L2 single-planar/MMAP está no adapter, mas nenhuma câmera foi validada neste perfil. |
| Vídeo | `VID-001=I`; `VID-002..004=T`; `VID-006=T` | Filas e captura CPU existem; faltam importação GPU, codec ativo e compositor. |
| Compartilhamento | `SHR-001..004=I`; `SHR-005=T` | Código Portal/PipeWire existe, mas picker/captura não foi exercitado sob servidor PulseAudio nativo; áudio local do sistema pendente. |
| Qualidade | `QA-001=I`; `QA-002=I`; `QA-003=I`; `QA-005=I`; `QA-006=I`; `QA-007=T`; `QA-008=T` | Contratos comuns foram executados em Linux; suíte/runtime, fluxos locais, baseline e CI seguem pendentes neste perfil. Criar e executar `tests/linux/kde_pulseaudio/`. |

### Linux KDE + PipeWire (`KDE PW`)

Evidência runtime disponível: Fedora 45 `x86_64` em Dell Inspiron 15 5510, KDE Plasma/KWin, Wayland com XWayland, PipeWire 1.6.12, Portal KDE ScreenCast v6, Intel Iris Xe e NVIDIA GeForce MX450 com driver proprietário 620.73.04. A tela interna `eDP-1` 1920×1080 foi capturada com consentimento. Não há monitor/câmera externos conectados. O X11 puro não foi auditado. `run-01.json` é histórico, anterior à troca de driver; `run-02.json` registra o estado atual.



**Estado atualizado em 05/12 (run-47–61; soak A/V corrigido passou):** o soak passivo do sink passou 15 min ([run-49](evidence/linux/kde_wayland_pipewire/2026-12-05/run-49.json)) e a recuperação limitada de PipeWire Video/Source passou nos testes de worker/política, sem ensaio físico ([run-56](evidence/linux/kde_wayland_pipewire/2026-12-05/run-56.json)). A rodada real de 30 frames confirmou Vulkan compute na MX450 e OpenH264 encode/decode; Vulkan Video não é anunciado, NVENC não existe nesta SKU MX450 e VA-API Intel não anuncia H.264 encode. A nova instrumentação identifica `ERROR_FORMAT_NOT_SUPPORTED` para importar o DMA-BUF YUYV, antes resumido como incompatibilidade genérica ([run-57](evidence/linux/kde_wayland_pipewire/2026-12-05/run-57.json)). A primeira seleção combinada ficou inativa ([run-58](evidence/linux/kde_wayland_pipewire/2026-12-05/run-58.json)); o soak ativo run-59 revelou o timestamp Portal congelado. Após o fallback para `CLOCK_MONOTONIC`, o diagnóstico de 30 s passou com áudio ativo e skew máximo de 233 ms ([run-60](evidence/linux/kde_wayland_pipewire/2026-12-05/run-60.json)). O soak corrigido de 15 min passou com 32.929 frames, 21.161 blocos de áudio e skew máximo de 221 ms ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). CI hospedada, Camera Portal com consentimento e hotplug físico externo seguem pendentes. O perfil permanece parcial.

Atualização de 05/12: [run-40](evidence/linux/kde_wayland_pipewire/2026-12-05/run-40.json) confirma build release, Clippy estrito e 221 testes aprovados; a MX450 executa Vulkan compute com driver 620.73.04. Vulkan Video H.264 não é anunciado e NVENC recusa a MX450, então o roundtrip físico usa OpenH264 software como fallback. [run-41](evidence/linux/kde_wayland_pipewire/2026-12-05/run-41.json) registra três medições exploratórias do fluxo completo. O laboratório também inclui agora o benchmark Linux com warmup, contadores da pipeline e JSON; [run-42](evidence/linux/kde_wayland_pipewire/2026-12-05/run-42.json) passou em runtime com câmera física. O lifecycle refinado em [run-43](evidence/linux/kde_wayland_pipewire/2026-12-05/run-43.json) confirma fullscreen no KWin; estado minimizado continua indisponível e oclusão não foi observada. A captura de tela interna confirmou o seletor Portal visível, mas [run-44](evidence/linux/kde_wayland_pipewire/2026-12-05/run-44.json) terminou por SIGTERM antes de devolver origem ou frames. [Run-45](evidence/linux/kde_wayland_pipewire/2026-12-05/run-45.json) registra build Release, Clippy e formatação após adicionar os soaks opt-in de sink e Portal+áudio. O seletor reaberto também expirou sem retorno ([run-46](evidence/linux/kde_wayland_pipewire/2026-12-05/run-46.json)). O perfil está parcialmente implementado/validado, não completo. Hotplug físico externo não foi testado porque o usuário não dispõe de câmera nem monitor externos neste host.

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001=V`; `FND-002=P`; `FND-003=P`; `FND-004=P`; `FND-005=V` | Fedora, arquitetura, sessão, Portal, PipeWire, devices, GPU e métricas foram identificados. `DeviceInventoryPort<CameraAccess>` agora enumera V4L2 sem iniciar stream e preserva categorias de erro; `DeviceInventoryPort<MicrophoneAccess>` enumera fontes `Audio/Source` do registry PipeWire sem abrir stream. Os dois testes de inventário passaram ([run-37](evidence/linux/kde_wayland_pipewire/2026-12-05/run-37.json)). O caminho de consentimento da Camera Portal para um remote PipeWire restrito está integrado, mas consentimento/captura ao vivo não foi validado. Negação/revogação real, ausência de device e lifecycle de todos os adapters seguem pendentes. |
| Detecção Linux | `LIN-001=V`; `LIN-002=V`; `LIN-003=V`; `LIN-004=P`; `LIN-005=P`; `LIN-006=P`; `LIN-007=P`; `LIN-008=V` | KWin, Wayland/XWayland, PipeWire e `pipewire-pulse` foram confirmados. Portal, registry, formatos e memória foram observados. Recovery de microfone e uma nova sessão Portal após restart do PipeWire passaram. A nova sessão Portal retomou frames, mas não foi observada nova seleção visual. Negação/cancelamento, remoção física de node e hotplug seguem sem validação; a recuperação automática do adapter PipeWire Video/Source passou nos testes de política, mas ainda não foi exercitada com source real. O seletor composto identificou `kde_pipewire` em runtime ([run-24](evidence/linux/kde_wayland_pipewire/2026-12-05/run-24.json)). A importação DMA-BUF não funciona no formato/modifier desta câmera em nenhuma das duas GPUs enumeradas. |
| Áudio | `AUD-001=P`; `AUD-002=P`; `AUD-003=P`; `AUD-004=P`; `AUD-006=T`; `AUD-008=P` | Microfone, playback, captura de sink e captura simultânea tela/áudio têm execução real. O soak passivo de saída durou 900,04 s: 42.184 blocos, zero overflow/starvation/fallback, buffers liberados 42.184/42.184 e threads/FDs de volta a 2/4 após stop ([run-49](evidence/linux/kde_wayland_pipewire/2026-12-05/run-49.json)). RSS estabilizou durante o stream e terminou +2,6 MiB acima do início. A primeira tentativa combinada ficou inativa ([run-58](evidence/linux/kde_wayland_pipewire/2026-12-05/run-58.json)) e o soak ativo run-59 identificou o timestamp Portal congelado. O diagnóstico de 30 s após o fix passou com skew máximo de 233 ms e lifecycle sem threads de captura persistentes ([run-60](evidence/linux/kde_wayland_pipewire/2026-12-05/run-60.json)); o soak ativo de 15 min passou com skew máximo de 221 ms ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). Troca de endpoint e recuperação física seguem pendentes. |
| Câmera | `CAM-001=P`; `CAM-002=P`; `CAM-003=P`; `CAM-004=P`; `CAM-005=P`; `CAM-006=P` | `/dev/video0` forneceu YUYV 1280×720. Cinco frames reais passaram por V4L2 → upload explícito → Vulkan compute YUYV→NV12 → readback → OpenH264 H.264 software encode/decode, sem drops. Preview Wayland apresentou 42 quadros em 5 s; a validação de 8 s recebeu 73 frames sem drops, confirmou 3 eventos de resize e um de escala. O soak de preview por 15 min recebeu e apresentou 8.991 frames, sem drops, e as três amostras de RSS/descritores ficaram constantes. Pedidos de fullscreen/minimização foram emitidos, mas o estado não foi confirmado; não houve evento de oclusão. Upload, row-pack, readback e upload de textura foram medidos. Importação direta DMA-BUF foi recusada por Intel e NVIDIA. A negociação física de modos/FPS e restauração do modo anterior passou; a câmera também reportou colorimetria BT.709/BT.601 limitado e timestamp no domínio SystemMonotonic; os controles de rotação/espelhamento não estavam disponíveis neste dispositivo ([run-39](evidence/linux/kde_wayland_pipewire/2026-12-05/run-39.json)). Permissões reais, DeviceBusy, oclusão e recuperação física após perda do source não foram exercitadas; V4L2 passou falha injetada e PipeWire Video/Source agora tem retry limitado coberto por testes do worker, sem ensaio físico. Cinco ciclos limpos de stop/reabertura passaram ([run-20](evidence/linux/kde_wayland_pipewire/2026-12-05/run-20.json)) e o retry após falha injetada recuperou a mesma identidade V4L2 ([run-29](evidence/linux/kde_wayland_pipewire/2026-12-05/run-29.json)). Soak de áudio/Portal segue pendente; hotplug físico externo não foi testado porque não há dispositivos externos disponíveis neste host. Ver também [run-07](evidence/linux/kde_wayland_pipewire/2026-12-05/run-07.json) e [run-13](evidence/linux/kde_wayland_pipewire/2026-12-05/run-13.json). |
| Vídeo | `VID-001=P`; `VID-002=P`; `VID-003=P`; `VID-004=P`; `VID-006=P` | Vulkan compute YUYV→NV12, preview WGPU, compositor NV12 Vulkan e adapters FFmpeg H.264 NVENC/VA-API/NVDEC/Vulkan Video com fallback OpenH264 estão implementados. 30 frames de câmera real completaram Vulkan compute e roundtrip OpenH264 ([run-57](evidence/linux/kde_wayland_pipewire/2026-12-05/run-57.json)). `PreferHardware` seleciona fallback com motivo; `RequireHardware` falha sem sessão. A MX450 tem zero NVENC, Intel VA-API não anuncia H.264 encode, e nenhum device físico deste host anuncia Vulkan Video; a importação DMA-BUF de YUYV retorna `ERROR_FORMAT_NOT_SUPPORTED`, com cópias de CPU/GPU medidas. Os adapters acelerados estão disponíveis para hosts compatíveis, mas nenhum codec H.264 acelerado abriu nesta máquina. Sincronização com fontes físicas independentes e importação zero-copy permanecem pendentes. |
| Compartilhamento | `SHR-001=P`; `SHR-002=P`; `SHR-003=P`; `SHR-004=P`; `SHR-005=P` | Portal KDE capturou o monitor interno 1920×1080 por MemFd, sem cópia explícita do adapter; tela+monitor de áudio rodaram simultaneamente; e Portal retomou após restart do PipeWire. O último seletor de tela retornou `Monitor`; a tentativa posterior `--window-only` retornou `Window` e entregou três frames 1920×1034 via MemFd, sem cópia explícita ou drops ([run-21](evidence/linux/kde_wayland_pipewire/2026-12-05/run-21.json)). A CLI não recebe título humano do objeto de stream; agora imprime IDs opacos e geometria quando presentes, mas esses campos aguardam confirmação live após timeout sem seleção ([run-31](evidence/linux/kde_wayland_pipewire/2026-12-05/run-31.json)). A chamada parented foi recusada, a primeira chamada sem pai expirou e duas tentativas anteriores `--window-only` expiraram ([run-16](evidence/linux/kde_wayland_pipewire/2026-12-05/run-16.json), [run-17](evidence/linux/kde_wayland_pipewire/2026-12-05/run-17.json), [run-19](evidence/linux/kde_wayland_pipewire/2026-12-05/run-19.json), [run-54](evidence/linux/kde_wayland_pipewire/2026-12-05/run-54.json)). Pause/resume, revogação/perda de origem e monitor externo continuam sem validação. Ver também [run-08](evidence/linux/kde_wayland_pipewire/2026-12-05/run-08.json). |
| Qualidade | `QA-001=P`; `QA-002=P`; `QA-003=V`; `QA-005=P`; `QA-006=P`; `QA-007=P`; `QA-008=P` | `cargo fmt`, Clippy estrito, build Release de todos os targets e `cargo test --workspace --all-targets --locked -- --quiet` passaram sem falhas em [run-48](evidence/linux/kde_wayland_pipewire/2026-12-05/run-48.json) e [run-53](evidence/linux/kde_wayland_pipewire/2026-12-05/run-53.json); YAML do workflow e `git diff --check` também passaram localmente. O soak de preview e os soaks de microfone/sink passaram ([run-13](evidence/linux/kde_wayland_pipewire/2026-12-05/run-13.json), [run-22](evidence/linux/kde_wayland_pipewire/2026-12-05/run-22.json), [run-49](evidence/linux/kde_wayland_pipewire/2026-12-05/run-49.json)). O workflow CI ainda aguarda runner hospedado. Restam seleção Portal+áudio, Camera Portal/negação real, recovery após perda física da câmera, importação DMA-BUF, sincronização física entre fontes independentes e observação de oclusão/minimização; a captura de janela entregou 3 frames em run-21. |

Comandos dos ensaios físicos desta execução, no diretório `native-media-engine/`:

```sh
SUPERIORTEAMS_V4L2_TEST_DEVICE=/dev/video0 cargo test --locked --offline -p superiorteams-media-engine-tests --test linux_v4l2_capture v4l2_camera_stream_delivers_retained_mmap_frames_and_stops -- --ignored --exact --nocapture
SUPERIORTEAMS_PIPEWIRE_VIDEO_TARGET=81 cargo test --locked --offline -p superiorteams-media-engine-tests --test linux_pipewire_video_capture captures_bounded_frames_from_the_selected_pipewire_source -- --ignored --exact --nocapture
SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET=53 cargo test --locked --offline -p superiorteams-media-engine-tests --test linux_pipewire_audio_capture selected_pipewire_microphone_stream_delivers_real_audio_blocks -- --ignored --exact --nocapture
SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET=53 SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK=51 cargo test --locked --offline -p superiorteams-media-engine-tests --test linux_pipewire_audio_playback pipewire_microphone_capture_and_playback_run_simultaneously -- --ignored --exact --nocapture
SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK=51 cargo test --locked --offline -p superiorteams-media-engine-tests --test linux_pipewire_audio_playback pipewire_tone_playback_is_received_by_the_selected_sink_monitor -- --ignored --exact --nocapture
SUPERIORTEAMS_PIPEWIRE_AUDIO_TARGET=53 cargo test --locked --offline -p superiorteams-media-engine-tests --test linux_pipewire_audio_recovery active_pipewire_audio_capture_reconnects_after_server_restart -- --ignored --exact --nocapture
cargo test --locked --offline -p superiorteams-media-engine-tests --test linux_portal_screen_capture portal_picker_connects_pipewire_and_delivers_real_screen_frames -- --ignored --exact --nocapture
```

Para o teste de recovery de áudio, execute o comando em um terminal e, após aparecer `PIPEWIRE_AUDIO_RECOVERY_CAPTURE_READY`, rode `systemctl --user restart pipewire.service` em outro terminal. O último comando abre o seletor KDE e exige selecionar a origem e consentir; a seleção de monitor interno está validada; a seleção `Window` também entregou três frames ([run-21](evidence/linux/kde_wayland_pipewire/2026-12-05/run-21.json)). A CLI não recebe título humano do objeto de stream; agora imprime IDs opacos e geometria quando presentes, mas esses campos aguardam confirmação live após timeout sem seleção ([run-31](evidence/linux/kde_wayland_pipewire/2026-12-05/run-31.json)). Recovery de Portal após restart do PipeWire foi executado nesta máquina e está registrado em `TEST_MATRIX.md`.

### Linux GNOME + PulseAudio (`GNOME PA`)

Nenhum runtime GNOME+PulseAudio real está registrado. Não aplicar resultados KDE nem classificar `pipewire-pulse` como PulseAudio nativo.

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001..005=I` | Core e probes Linux existem; sem execução em sessão GNOME+PulseAudio. |
| Detecção Linux | `LIN-001..008=I` | Testes fixtures/modelos e código de probes existem; GNOME/Mutter, daemon Pulse real, Portal/backend não foram validados neste runtime. |
| Áudio | `AUD-001=P`; `AUD-002=P`; `AUD-003=P`; `AUD-004=P`; `AUD-006=T`; `AUD-008=P` | Mic integrado entregou PCM não silencioso a 48 kHz estéreo e buffers foram liberados. Mic e playback também passaram simultaneamente: 138 blocos capturados, 68.400 frames reproduzidos, zero underflow, overflow ou cópia de staging/output. Playback/monitor sink captou o tom, pico 0,12. Houve 749 tentativas não bloqueantes de aquisição sem buffer durante o polling do produtor. Captura ativa de microfone reconectou uma vez após restart do PipeWire, sem overflow/starvation e com leases equilibrados. Sincronização com tela, troca de endpoint e ensaio longo seguem pendentes. |
| Câmera | `CAM-001..003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=T` | V4L2 e contracts de frames existem, mas nenhum device/session deste perfil foi testado. |
| Vídeo | `VID-001=I`; `VID-002..004=T`; `VID-006=T` | Código de fila/captura CPU existe com GPU, codec e compositor pendentes no perfil. |
| Compartilhamento | `SHR-001..004=I`; `SHR-005=T` | Código Portal existe, mas nenhum Portal GNOME/session/stream deste perfil foi iniciado; Pulse loopback associado à tela segue pendente. |
| Qualidade | `QA-001=V`; `QA-002=V`; `QA-003=V`; `QA-005=P`; `QA-006=P`; `QA-007=T`; `QA-008=P` | A suíte `superiorteams-media-engine-tests` e os testes físicos de câmera, mic+playback simultâneos, sink monitor, Portal e recovery de captura após restart passaram neste host. Build workspace passou. Streams fechados e leases foram liberados. Restart de vídeo/Portal e hotplug não foram executados; as métricas são exploratórias e não há fluxo completo câmera→codec nem screen+audio. CI segue pendente. |

### Linux GNOME + PipeWire (`GNOME PW`)

Nenhum runtime GNOME+PipeWire está registrado. O adapter PipeWire e os casos exercitados no KDE são implementação compartilhável, não prova de GNOME Shell/Mutter, backend Portal GNOME, WirePlumber ou comportamento real deste perfil.

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001..005=I` | Core e adapters existem; desktop/sessão, permissions e devices deste perfil não foram executados. |
| Detecção Linux | `LIN-001..008=I` | Código de detecção e PipeWire/Portal existe e tem fixtures/KDE tests; GNOME/Mutter/portal backend não foram testados neste runtime. |
| Áudio | `AUD-001..004=T`; `AUD-006=T`; `AUD-008=T` | Não há adapter de streams PulseAudio; captura/reprodução/loopback e AEC pendentes. |
| Câmera | `CAM-001..003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=T` | Source PipeWire e V4L2 existem mas não foram executados em GNOME; sem preview/GPU/encoder neste perfil. |
| Vídeo | `VID-001=I`; `VID-002..004=T`; `VID-006=T` | Frames e filas CPU do adapter são reaproveitáveis; GPU, encoder, decoder e compositor ainda aguardam validação. |
| Compartilhamento | `SHR-001..005=I` | Portal/PipeWire monitor e captura de sistema estão codificados, mas nenhum stream GNOME real foi provado; áudio do sistema ainda precisa ser associado à sessão de captura. |
| Qualidade | `QA-001=I`; `QA-002=I`; `QA-003=I`; `QA-005=I`; `QA-006=I`; `QA-007=T`; `QA-008=T` | Contratos comuns passaram em outra configuração Linux. Suíte de perfil, runtime, fluxos locais, baseline e CI seguem pendentes. Criar e executar `tests/linux/gnome_pulseaudio/`. |

## Detecção automática de ambiente Linux — checklist comum dos quatro perfis

A detecção não pode depender somente de `XDG_CURRENT_DESKTOP`, `XDG_SESSION_TYPE`, presença de pacote ou nome de executável. O adapter deve confrontar hints com conexão/protocolo Wayland/X11, owners D-Bus, identidade do servidor de áudio, PipeWire registry, Portal configurado/ativo, devices e GPU. Desktop, sessão gráfica, áudio, captura Portal, câmera e GPU são eixos separados; caso híbrido ou evidência contraditória permanece `Unknown`/ambígua e deve explicar por quê, sem selecionar silenciosamente o caminho mais conveniente.

| Gate | Estado da implementação/teste | Estado de execução |
|---|---|---|
| Distinguir Wayland, X11, XWayland/misto, headless, desconhecido e hints contraditórios por evidência de conexão/protocolo. | **Implementado/testado com fixtures:** `media-platform/src/linux_model.rs`, probes em `media-platform/src/linux.rs`, `tests/linux/runtime_detection.rs` e `x11_extensions.rs`. | KDE Fedora real confirmou Wayland + XWayland; X11 puro, outros desktops e headless live não foram auditados por perfil. |
| Identificar KDE/KWin, GNOME/Mutter, wlroots e compositor desconhecido por protocolos/owners D-Bus; ausência/timeout é resultado próprio. | **Implementado parcialmente/testado com fixtures:** `tests/linux/compositor_detection.rs`, `desktop_hints.rs`; a evidência live é KDE. | GNOME/Mutter e wlroots reais não auditados. |
| Distinguir PulseAudio nativo de `pipewire-pulse`, PipeWire nativo, ALSA e JACK sem iniciar services; detectar input/output existentes. | **Implementado parcialmente/testado:** classificação Pulse e prioridade de backend têm fixtures em `tests/linux/audio_backend_detection.rs`; PipeWire, ALSA e JACK são sondados. Não há adapter de áudio Pulse stream. | PipeWire nativo foi observado em KDE/PW; PulseAudio nativo e compatibilidade `pipewire-pulse` por perfil não foram validados em host real. |
| Detectar Portal service/interface/versão, backend selecionado, cancelamento, FD e negociação de stream. | **Implementado/testado** em modelos e Portal KDE; falhas/versões cobertas por contrato. | KDE Portal v6 abriu o picker; monitor interno foi capturado por MemFd após consentimento, e a seleção `Window` entregou três frames ([run-21](evidence/linux/kde_wayland_pipewire/2026-12-05/run-21.json)). Cancelamento, revogação e outros portais continuam pendentes. |
| Descobrir PipeWire server/core/registry/nodes e MemPtr/MemFd/DmaBuf/MemId; detectar restart/removal e diferenciar captura ativa de capacidade anunciada. | **Implementado/testado parcialmente**; `tests/linux/kde_wayland_pipewire/` cobre memória/streams/recovery. | Este host provou streams ativos de mic, playback, câmera e Portal com F32, YUYV, DMA-BUF e MemFd. Uma captura ativa de microfone reconectou após restart do serviço; remoção de node e restart/recovery de vídeo/Portal seguem sem execução neste host. |
| Inventariar V4L2, formatos, acesso, single/multi-planar e erro de device; inventariar Vulkan vendor/API/extensões/driver sem alegar importação real. | **Implementado parcialmente/testado** com fixtures `v4l2_capture.rs`, `gpu_vendor_detection.rs`, `vulkan_extensions.rs`. | Webcam passou por V4L2 single-planar MMAP; Intel Iris Xe, NVIDIA MX450 com driver proprietário e llvmpipe foram enumerados. Vulkan compute funciona no NVIDIA; import DMA-BUF direto falhou para o formato/modifier negociado. Multi-planar, busy/removal e sincronização por fence seguem pendentes. |
| Selecionar automaticamente `KDE PA`, `KDE PW`, `GNOME PA` ou `GNOME PW` a partir das evidências independentes; classificar ambientes híbridos/ambíguos e explicar seleção/fallback. | **Implementado e testado com fixtures.** `select_linux_media_profile` seleciona os quatro pares a partir de provas de compositor, sessão e server identity e rejeita hints contraditórios. A execução live disponível confirmou KDE + PipeWire; os outros três perfis ainda não têm runtime próprio. | Só KDE/PW tem perfil real registrado; os outros três perfis não foram auditados em runtime. |
| Executar os mesmos casos de contrato/integração, isolados por profile e por sessão Wayland/X11 aplicável. | **Pendente como matriz completa.** Há cenários comuns e uma árvore de testes KDE/Wayland/PipeWire; três árvores de perfil faltam. | Não declarar Linux multiplataforma completo com base numa VM KDE/PW. |

### Identificação e seleção Linux ainda requerem estes casos

- [ ] `LIN-001/002`: probes recusados, timeout, sessão sem compositor, XWayland com DISPLAY presente, hints falsos/ausentes e compositor desconhecido.
- [ ] `LIN-003`: PulseAudio nativo identificado por server identity; `pipewire-pulse` classificado como PipeWire+compatibilidade; PipeWire nativo e grafo ativo diferenciados; ALSA/JACK disponíveis/ausentes sem iniciar daemons.
- [ ] `LIN-004`: Portal ausente, interface antiga, vários backends, `portals.conf`, owner escolhido/recusado, cancelamento/negação, FD inválido e revogação.
- [ ] `LIN-005`: PipeWire connection refused/timeout, registry vazio, node removido, formatos incompatíveis, cada memory type, restart/recovery dos streams Portal/vídeo e tentativa limitada sem reusar FD obsoleto. A captura de microfone ativa já recuperou uma vez após restart do serviço neste host.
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
- **Linux:** fixtures de runtime/compositor/audio/Portal/V4L2/Vulkan e integração no perfil KDE Wayland+PipeWire. A suíte `superiorteams-media-engine-tests` passou neste Fedora 45 x86_64; os testes físicos de câmera, áudio, Portal e GPU foram executados separadamente. Os três outros perfis Linux não têm diretórios/teste de runtime próprio ainda. A cobertura de 4 perfis não está concluída.
- **Windows:** Media Foundation inventory, contrato de frame da câmera, roundtrip de software H.264 e WGC support/contracts; captura física de câmera e WGC ficam ignoradas. WASAPI não existe no adapter atual.
- **Fluxos standalone:** Mac tem roundtrip local com câmera física, loopback acústico e tela com áudio do sistema em dois ciclos. KDE/Wayland+PipeWire comprovou streams reais de câmera, tela e áudio; 30 frames completaram câmera→Vulkan compute→H.264 software→decode ([run-57](evidence/linux/kde_wayland_pipewire/2026-12-05/run-57.json)), tela+monitor de áudio foram capturados juntos, preview Wayland passou um soak de 15 min sem drops e Portal recuperou após restart do PipeWire. Resize do preview tem validação parcial. KWin confirmou entrada e saída de fullscreen em run-43; o estado de minimização não é exposto pelo winit em Wayland, nenhum evento de oclusão chegou e fechamento manual segue sem validação. A captura Portal de janela entregou três frames em run-21. A tentativa inativa run-58 foi seguida pelo soak ativo run-59, que expôs timestamps Portal congelados; o diagnóstico corrigido de 30 s passou com skew máximo de 233 ms ([run-60](evidence/linux/kde_wayland_pipewire/2026-12-05/run-60.json)), e o soak completo de 15 min passou com skew máximo de 221 ms ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). Permanecem pendentes permissões negativas e recovery após perda do source da câmera; o soak de microfone passou (run-22), e o soak passivo de sink passou em run-49. Cinco ciclos limpos de stop/reabertura da câmera passaram (run-20). O aceite por alvo segue em `QA-008`.
- **CI:** `.github/workflows/native-media-engine-linux.yml` executa formatação, build, suíte workspace e Clippy no Ubuntu; ainda não há resultado de runner hospedado. `QA-007` está implementado, aguardando execução pelo CI.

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
| `LIN-005/007`, DMA-BUF | PipeWire classifica MemPtr/MemFd/DmaBuf/MemId. A câmera exporta DMA-BUF, mas a importação Vulkan falha para o formato/modifier negociado tanto na Intel Iris Xe quanto na NVIDIA MX450 com driver proprietário. Portal de tela entrega MemFd. A rota H.264 CPU/software funciona como fallback explícito. | Corrigir/negociar formatos/modifiers suportados e implementar processamento/consumo GPU com sincronização; testar outros devices e manter o fallback CPU observável. |
| `VID-002`, cor/HDR | Captura física do XDR interno via ScreenCaptureKit passou em P3/PQ nos presets local e canônico; P010 PQ/HLG em BT.2020 e Display P3 passou pela seleção de attachments e tone mapping Metal→sRGB em fixtures. | Exercitar playback de conteúdo HDR conhecido e medir/inspecionar apresentação EDR visual; os presets ScreenCaptureKit testados emitem P3/PQ, enquanto HLG físico permanece sem source nesta máquina. |
| `VID-006`, efeitos | Compositor Mac aceita até nove tiles de formato conhecido. | Layouts, overlays, efeitos, consumo de energia e mais fontes locais independentes. |
| Processamento de áudio | PCM, conversão e métricas têm implementação parcial por alvo. | Avaliar mixagem de fontes locais, AEC/NR/AGC e codecs adicionais conforme o uso da engine. |
| Codec/hardware | H.264/HEVC Mac e H.264 MFT software no Windows têm evidência. | Expandir codecs/profiles e validar perfis de driver/GPU além do mínimo MVP, com fallback observável. |
| Diagnóstico/benchmark | Mac tem medições exploratórias e Linux tem métricas de stream. | Profiles adicionais, energia/Instruments, thresholds de regressão e automação depois de fixar baselines. |

## Achados da auditoria e reclassificações

A leitura estática dos crates, manifests, adapters, testes e documentos encontrou:

- `media-core` fornece contratos para frames, capabilities, métricas, codecs de vídeo, ciclo de vida e filas. `media-platform` contém os adapters por OS e `media-engine-lab` exercita a API local.
- **macOS tem a fatia local mais avançada:** AVFoundation, CoreAudio capture/playback/process tap, ScreenCaptureKit/picker, Metal import/process/compositor, VideoToolbox e preview de diagnóstico. Testes/evidências incluem formatos/FPS, 15 min preview, captura física XDR→P3/PQ, fixtures HDR PQ/HLG e encode/decode acelerado local. Permanecem os limites listados no ledger e em `KNOWN_LIMITATIONS.md`.
- **Linux tem probes e streams PipeWire/V4L2**, Portal ScreenCast, capture/playback PipeWire e conversão/composição por compute Vulkan. KDE/Wayland+PipeWire passou em runtime neste Fedora 45 x86_64: câmera, mic, playback/monitor e Portal entregaram dados reais. Câmera→Vulkan→H.264 software→decode passou com upload/readback explícitos; duas fontes NV12 sintéticas foram compostas e conferidas no MX450. Importação direta do DMA-BUF da câmera foi recusada. O Portal usou MemFd para a tela. O `libpulse-binding` é usado para probe, não prova implementação de captura/playback PulseAudio.
- **Windows tem mais que inventário:** Source Reader assíncrono e retenção IMFSample, sessões MFT H.264/HEVC e adapter Windows Graphics Capture com surfaces D3D11 estão implementados. O roundtrip ativo validado foi H.264 software com frames sintéticos; nenhum frame físico de câmera/tela nem aceleração MFT foi comprovado.
- Windows precisa de captura, playback e loopback WASAPI. Linux precisa dos streams PulseAudio nativos para os perfis com esse servidor. Linux e Windows ainda têm lacunas de processamento e aceleração, conforme os checklists por alvo.

Reclassificações aplicadas nesta normalização:

1. Antigos `[x]` de detecção/Portal sob “KDE + PulseAudio” foram reclassificados para **implementado ou fixture, execução KDE+PA pendente**. O registro live era Fedora KDE/Wayland + PipeWire, não PulseAudio nativo.
2. KDE+PipeWire tem evidência atual em Fedora 45 x86_64: Portal capturou a tela interna por MemFd; V4L2/PipeWire, microfone e playback/monitor entregaram dados reais; câmera→Vulkan compute→H.264 software→decode passou com upload/readback contados. O teste histórico de importação DMA-BUF não representa o driver atual: a tentativa com o formato/modifier negociado falhou em Intel e NVIDIA.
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
- **Linux — parcial para o objetivo estrito:** 30 frames reais completaram câmera→Vulkan compute→H.264 OpenH264 software→decode no MX450 ([run-57](evidence/linux/kde_wayland_pipewire/2026-12-05/run-57.json)); o fallback CPU passou tanto forçado quanto após simular ausência do ICD Vulkan. Duas fontes NV12 sintéticas foram compostas por Vulkan em uma saída BGRA e verificadas pixel a pixel ([run-15](evidence/linux/kde_wayland_pipewire/2026-12-05/run-15.json)). O preview passou 15 min sem drops; resize teve 3 eventos e escala 1; run-43 confirmou entrada/saída de fullscreen, mas a oclusão não ocorreu, o estado minimizado segue indisponível pelo winit/Wayland e o fechamento manual continua sem validação. Upload/readback e conversões estão contados; importação DMA-BUF direta falha nas duas GPUs com `ERROR_FORMAT_NOT_SUPPORTED`. Tela + monitor de áudio passaram no diagnóstico ativo de 30 s após correção do timestamp Portal, com skew máximo de 233 ms ([run-60](evidence/linux/kde_wayland_pipewire/2026-12-05/run-60.json)); o soak completo corrigido passou com skew máximo de 221 ms ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). Portal recuperou após restart. O driver NVIDIA funciona para Vulkan compute; a matriz oficial NVIDIA confirma zero NVENC na MX450, e o iHD ativo não anuncia H.264. Este host não anuncia Vulkan Video. O workflow Linux existe, mas aguarda runner. Permissões negativas/revogação real, recovery após perda do source da câmera, composição de fontes físicas independentes, baseline e hotplug físico externo continuam pendentes. Hotplug físico externo não foi testado porque não há dispositivos externos disponíveis neste host. Ver `NATIVE_RENDERING.md` e evidências citadas nesta matriz.
- **Windows — parcial, sem prova ponta a ponta:** captura MF pode reter `IMFSample` com D3D11 e o encoder MFT aceita esse sample nativo após validar LUID; WGC retém `ID3D11Texture2D`. Porém saída encode→packet e packet→decoder fazem cópias via `copy_sample_buffers`/buffer MF, e ainda faltam integração do pipeline GPU, profiling e teste físico câmera→encoder HW. Ver o mapa estático em `NATIVE_RENDERING.md`.
- **Zero-copy ponta a ponta:** objetivo de otimização. A prova distingue alias/importação, transformação GPU, cópia CPU, readback e transferências internas por caminho e adapter.

### Pendências de validação por alvo

- Windows precisa de WASAPI. Os dois perfis Linux PulseAudio precisam dos streams nativos e de ensaios próprios. Hoje o runtime Linux registrado é KDE + Wayland + PipeWire.
- O host Linux exercitado é Fedora 45 x86_64 com Intel Iris Xe, NVIDIA MX450/driver proprietário 620.73.04 e llvmpipe. O import DMA-BUF da câmera falhou em Intel e NVIDIA. O driver NVIDIA executou Vulkan compute; a matriz NVIDIA lista zero NVENC na MX450, e VA-API Intel não anunciou perfil H.264 de encode. Vulkan Video não foi anunciado; o capability report registra ausência dos flags em NVIDIA, Intel e llvmpipe ([run-25](evidence/linux/kde_wayland_pipewire/2026-12-05/run-25.json)). Vulkan compute por upload explícito e roundtrip H.264 OpenH264 software passaram com câmera real. Os adapters Linux FFmpeg para NVENC/VA-API/NVDEC estão integrados; a sonda não encontrou engine H.264 acelerada disponível neste host. DMA-BUF zero-copy continua sem prova.
- O CAM-003 do Mac foi validado com C920: IOKit detectou a remoção USB durante captura, `DeviceDisconnected` encerrou o stream, o ID ausente foi recusado e, após reconectar, a captura voltou a entregar frames. A falha pós-lease também restaurou modo/FPS e reabriu a câmera com frames nativos. A execução integrada adicional que combina hotplug e lease ativa aguarda evento físico; o ramo exclusivo `DeviceBusy` não ocorreu porque AVFoundation permitiu concorrência. Hotplug físico de monitor segue sem validação. Captura HDR P3/PQ pelo ScreenCaptureKit no XDR interno passou; playback de conteúdo HDR conhecido e avaliação visual/luminosa EDR continuam sem execução.
- O aceite completo pela API local continua aberto em `QA-008` por alvo. CI e limites numéricos aprovados seguem como trabalho de release.
