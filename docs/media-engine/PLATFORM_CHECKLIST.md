# Matriz de paridade e checklist da Native Media Engine

**Atualizado em:** 2026-12-06
**Foco de implementação vigente:** concluir o perfil standalone Linux KDE + PipeWire em Wayland/XWayland no Fedora 45 x86_64. As seções de macOS e Windows preservam evidência independente.
**Autoridade dos estados de feature:** [checklist V2](PLATFORM_CHECKLIST_V2.md); este documento preserva a matriz original e o histórico.
**Escopo da atualização:** fechar os gates Linux já listados, registrar fallback de codec, sincronização A/V, ciclo de vida e limitações físicas do host.

Este documento consolida o estado observado e o destino incremental da engine. A engine continua standalone, headless e separada do app Tauri. As seis colunas da matriz são ambientes de validação independentes: Windows 11, macOS e quatro combinações Linux. Código compartilhado pode atender mais de um ambiente, mas a evidência de um perfil não conclui os outros.

A documentação técnica continua sendo fonte para detalhes e evidência: [arquitetura](ARCHITECTURE.md), [capacidades por plataforma](PLATFORM_CAPABILITIES.md), [matriz de testes e resultados](TEST_MATRIX.md), [limitações](KNOWN_LIMITATIONS.md), [roadmap de execução](MIGRATION_ROADMAP.md), [baseline de desempenho](PERFORMANCE_BASELINE.md) e [decisões](DECISIONS.md). Antes de uma fatia Apple, consultar também [GStreamer no macOS](GSTREAMER_MACOS_REFERENCE.md), conforme D-019.

## Escopo e perfis

A meta final é comunicação audiovisual bidirecional de baixa latência, incluindo chamadas individuais e em grupo, áudio, câmera, compartilhamento de tela/janela/áudio e integração RTC/Teams. A ordem de entrega é incremental: primeiro a engine autônoma e seus adapters; a sinalização, a integração de chamadas e a ligação ao SuperiorTeams são fases explícitas, não capacidade já implícita nos streams locais.

- **WIN:** Windows 11, com runtime, edição/arquitetura, driver, dispositivos e sessão registrados para cada execução.
- **MAC:** macOS, com versão, chip, dispositivos, permissões TCC e APIs efetivamente iniciadas registrados.
- **KDE PA:** KDE Plasma/KWin e daemon PulseAudio real. Se o servidor Pulse for `pipewire-pulse`, classificar como PipeWire e registrar a compatibilidade Pulse separadamente.
- **KDE PW:** KDE Plasma/KWin e conexão funcional ao grafo PipeWire. `pipewire-pulse` pode coexistir como compatibilidade sem mudar o perfil.
- **GNOME PA:** GNOME Shell/Mutter e daemon PulseAudio real, não `pipewire-pulse`.
- **GNOME PW:** GNOME Shell/Mutter e conexão funcional ao grafo PipeWire; registrar `pipewire-pulse` separadamente.

Os perfis de áudio não substituem a identificação de sessão gráfica. Em cada perfil Linux registrar também Wayland, X11/Xorg, XWayland/mista ou headless. Para captura de tela, o Portal/PipeWire pode ser uma dependência de vídeo mesmo quando o servidor de áudio selecionado é PulseAudio; os dois eixos são detectados separadamente.

## Estado executivo — MVP standalone macOS

**Estado atual: CONCLUÍDO — MVP standalone macOS no host e nos perfis de hardware registrados abaixo.** As cinco frentes executivas do MVP standalone estão comprovadas com API nativa, testes `release`, recuperação/soak e gates host-specific. Este estado não declara concluídos Linux, Windows, RTC/chamadas, nem perfis de hardware que não foram testados.

O marco standalone entrega a engine Rust headless e testável no Mac para acesso a dispositivos, captura/processamento local, encode/decode disponíveis no hardware e compartilhamento local. **Não exige nesta fase Tauri, chamadas Teams ou runtime Linux/Windows.** Esses itens pertencem ao MVP integrado multiplataforma descrito mais adiante e não devem fazer o avanço do marco Mac parecer maior ou menor.

### Comprovado no Mac

- [x] Captura de câmera física em modos/FPS variados, troca entre dispositivos, desconexão USB e recuperação após reconexão; falha parcial também restaura o modo anterior.
- [x] Pipeline local de vídeo com AVFoundation, importação/processamento Metal e encode/decode H.264 e HEVC acelerados por VideoToolbox neste host.
- [x] Captura física de tela/janela com ScreenCaptureKit e Metal; pause/resume, janela fechada, cursor e remoção/reconexão do monitor menor foram exercitados em stream ativo.
- [x] Captura de microfone, playback e process tap de áudio do sistema exercitados separadamente; um ensaio simultâneo de câmera + microfone mediu clocks por 10 s.
- [x] Pause/resume do mesmo stream ScreenCaptureKit: nenhum frame completo novo durante a pausa de 500 ms, entrega retomada e stop limpo ([evidência](evidence/macos/screen-capture-pause-resume/2026-12-03/run-01.json)).

### Fechamento do MVP standalone macOS — cinco frentes concluídas

- [x] **Permissões e falhas de inicialização:** negação sem prompt e falha antes do start passaram no adapter para câmera, microfone e tela (`permission_denial.rs`). Falhas injetadas depois da abertura/configuração nativa limparam e reabriram C920, AudioUnit e ScreenCaptureKit em três execuções seriais por adapter; a repetição atual em `release` também passou ([repetições](evidence/macos/recovery-cleanup-repetitions/2026-12-04/run-01.json), [verificação atual](evidence/macos/recovery-cleanup-repetitions/2026-12-04/run-03.json)). TCC real foi revogado e testado em um runner nativo isolado em processos novos: câmera, microfone e tela recusaram start; após reconsentimento, voltaram a capturar no device selecionado e encerraram limpos ([câmera](evidence/macos/permission-revocation/2026-12-04/camera-tcc-run-02.json), [tela](evidence/macos/permission-revocation/2026-12-04/screen-tcc-run-02.json), [microfone](evidence/macos/permission-revocation/2026-12-04/microphone-tcc-run-01.json)). O comportamento ativo também foi validado: o gate do microfone interrompe leitura/entrega após a revogação; AVFoundation e ScreenCaptureKit mantiveram as sessões existentes enquanto o processo ainda reportava autorização, e os processos novos foram negados. Para ScreenCaptureKit, a Apple documenta reiniciar o app após conceder Screen Recording para ativar captura ([documentação Apple](https://developer.apple.com/documentation/screencapturekit/capturing-screen-content-in-macos?language=objc)). O runner isolado valida o comportamento real do TCC do sistema; o contrato de preflight/recusa da engine é exercitado separadamente pelo teste de adapter. Portanto, estados negado/revogado, denied-start, recovery e cleanup do MVP foram validados, com a semântica de sessão viva registrada sem alegar stop. Nenhuma alteração em Linux/Windows (`FND-002`, `FND-004`).
- [x] **Fluxo local de áudio:** microfone e playback passaram no loopback acústico; a composição de compartilhamento com áudio do sistema, playback simultâneo, formatos e clocks explícitos, conversão quando necessária, métricas e stop/restart passou no Mac ([evidência](evidence/macos/screen-share-system-audio/2026-12-03/run-01.json)). O tap entregou 48 kHz estéreo e playback negociou 44,1 kHz estéreo; 68 blocos por ciclo passaram pelo conversor sem alocação. O fluxo com câmera C920 e microfone também rodou junto com tela, tap e playback por seis ciclos de 60 s ([evidência](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-release-run-01.json)); o microfone entregou blocos, mas permaneceu sem sinal acústico mensurável nessa execução. Isso fecha o fluxo standalone local; `AUD-*` e `SHR-005` continuam parciais no ledger maior por faltarem codec/transporte RTC, AEC/mixer, latência ponta a ponta e soak/reconnect prolongados.
- [x] **Metadados de câmera:** orientação, espelhamento e metadata por frame passaram em ambas as câmeras externas conectadas no Mac (`CAM-005`); uma câmera integrada estava suspensa e não foi incluída ([evidência](evidence/macos/camera-frame-metadata/2026-12-03/run-01.json)).
- [x] **Ciclo de vida de tela:** hotplug físico em stream ativo no DELL P2219H 1920×1080 removeu o alvo, causou 1 falha nativa, entregou 0 frames após a perda, recusou resume como stream terminal e limpou sem erro. A janela controlada sustentou 172 frames (22,53 FPS), cursor visível, rejeitou o ID fechado e drenou 3 callbacks finais em 90 ms antes do stop limpo. Resize, HiDPI, oclusão, troca entre displays e pause/resume também passaram. Um teste combinado removeu o display 1920×1080 enquanto C920, microfone, process tap e playback seguiam ativos e confirmou captura novamente após reconectar ([hotplug](evidence/macos/screen-display-hotplug/2026-12-04/run-02.json), [hotplug combinado](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-display-hotplug-run-01.json), [janela](evidence/macos/screen-window-lifecycle/2026-12-04/run-01.json), `SHR-004`).
- [x] **Confiabilidade e desempenho do conjunto:** três execuções `release` independentes com dois ciclos por execução estabeleceram baseline concorrente e gates aprovados para C920 + microfone + tela externa + process tap + playback; o soak desta configuração durou 30 min em dois ciclos de 15 min, com stop/reopen limpo. O soak de 30 min da C920, recovery após hotplug físico do display com os fluxos ativos e os testes de cleanup/reabertura dos três adapters também passaram ([gates e baseline](PERFORMANCE_BASELINE.md), [soak concorrente](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-soak-30min.json), [recovery após hotplug](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-display-hotplug-run-01.json), [cleanup atual](evidence/macos/recovery-cleanup-repetitions/2026-12-04/run-03.json)). O aceite se limita ao Mac M4, devices/configurações medidos e aos gates aprovados de captura/drenagem e câmera→Metal. O experimento separado de compute concorrente não ganhou gate de sincronização/apresentação e não é condição adicional deste MVP; nenhuma nova otimização de performance foi adicionada para fechar esta caixa (`QA-002`, `QA-005..006`).

**Como ler o estado:** as cinco frentes executivas acima encerram o checklist do MVP standalone macOS no escopo e host declarados. Os ledgers globais continuam mostrando trabalho para Linux/Windows, RTC/chamadas e capacidades além do MVP standalone; eles não reabrem estas cinco frentes do Mac.

**Fora do marco standalone atual, mas ainda necessário para o MVP integrado:** transporte/RTC, mídia de peers, chamadas, interoperabilidade Teams, integração Tauri e execução nativa Linux/Windows. A conclusão desses itens continua obrigatória para chamar o produto multiplataforma integrado de MVP; consulte [Critérios do MVP integrado](#critérios-de-conclusão-do-mvp-integrado-multiplataforma).

## Evidência da arquitetura hexagonal

A [arquitetura](ARCHITECTURE.md) descreve os Application Services coesos, seus ports, os adapters e a composition root. A camada `media-application` não usa Use Case per Operation: as operações já existentes são métodos de `DeviceService`, `PermissionService`, `DiagnosticsService`, `AudioService`, `CameraService`, `VideoService` e `ScreenSharingService`; lifecycle permanece no objeto `ManagedMediaSession`. As classificações de feature nas tabelas abaixo preservam a evidência funcional histórica e não mudam por esta correção. As mudanças e validações desta etapa ficam limitadas ao macOS; implementação e testes de Linux/Windows não são alterados nesta etapa. Os estados Linux continuam separados por runtime e backend de áudio.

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

`V` se aplica somente à capacidade e ao alcance descritos. Um frame processado localmente não prova transmissão RTC; um picker aberto não prova chamada real; uma MFT encontrada não prova aceleração ativa. Build, mocks, fixtures sintéticas, extensões anunciadas e teste de API passivo não provam hardware em uso. As evidências completas e comandos ficam em `TEST_MATRIX.md` e nos JSONs referenciados por ele.

## Matriz consolidada de paridade

A tabela mostra o estado do caminho principal de cada capacidade, não o suporte integral da plataforma. Cada linha aponta para os requisitos atômicos e suas pendências no checklist abaixo. `P` inclui tanto uma fatia funcional incompleta quanto um fluxo local cuja etapa remota ainda não existe; o ledger por ambiente explica a diferença.

| Funcionalidade | WIN | MAC | KDE PA | KDE PW | GNOME PA | GNOME PW |
|---|:---:|:---:|:---:|:---:|:---:|:---:|
| Detecção de ambiente (`FND-001`, `LIN-001..008`) | `V` | `V` | `A` | `P` | `A` | `A` |
| Captura de áudio/microfone (`AUD-001`) | `T` | `P` | `T` | `P` | `T` | `I` |
| Reprodução de áudio remoto (`AUD-002`) | `T` | `P` | `T` | `P` | `T` | `I` |
| Captura de áudio do sistema (`AUD-003`) | `T` | `P` | `T` | `P` | `T` | `I` |
| Cancelamento de eco, ruído e ganho (`AUD-006`) | `T` | `T` | `T` | `T` | `T` | `T` |
| Captura de câmera (`CAM-001..003`) | `I` | `P` | `I` | `P` | `I` | `I` |
| Preview nativo (`CAM-004`) | `T` | `V` | `T` | `T` | `T` | `T` |
| Hardware encoding (`VID-003`) | `I` | `V` | `T` | `T` | `T` | `T` |
| Hardware decoding (`VID-004`) | `I` | `V` | `T` | `T` | `T` | `T` |
| Vídeo remoto (`VID-005`) | `T` | `T` | `T` | `T` | `T` | `T` |
| Compartilhar tela (`SHR-001`, `002`, `006`) | `I` | `P` | `I` | `P` | `I` | `I` |
| Compartilhar janela (`SHR-001`, `003`, `006`) | `I` | `P` | `I` | `I` | `I` | `I` |
| Compartilhar áudio (`SHR-005..006`) | `T` | `P` | `T` | `P` | `T` | `I` |
| Múltiplos participantes (`VID-006`, `RTC-003`, `CALL-002`) | `T` | `P` | `T` | `T` | `T` | `T` |
| Integração RTC (`RTC-001..004`, `APP-001`) | `T` | `T` | `T` | `T` | `T` | `T` |
| Testes E2E de chamada (`QA-004`) | `T` | `T` | `T` | `T` | `T` | `T` |
| Estabilidade de chamada e recuperação (`FND-004`, `AUD-008`, `CAM-003`, `QA-005`) | `I` | `P` | `I` | `P` | `I` | `I` |

**Leitura dos estados parciais:** o Mac tem captura/processamento/preview locais e codecs VideoToolbox acelerados neste dispositivo, mas não recebe mídia remota nem participa de chamada RTC. KDE+PipeWire foi exercitado no Fedora x86_64: V4L2 e a câmera PipeWire importaram DMA-BUF como storage `VkBuffer` na Intel Iris Xe; os frames passaram por Vulkan compute sem CPU source read/row-pack/upload e completaram encode/decode H.264 OpenH264 ([run-12](evidence/linux/kde_wayland_pipewire/2026-12-06/run-12.json), [run-18](evidence/linux/kde_wayland_pipewire/2026-12-06/run-18.json)). A NV12 ainda faz readback para o encoder software. Importação DMA-BUF do Portal, output GPU-residente, outros formatos/modifiers, permission denial/revogação, hotplug físico externo e integração RTC seguem pendentes. Windows tem APIs de câmera, MFTs e WGC implementadas, porém o caminho de câmera/tela física não foi iniciado e os MFTs observados foram software. `KDE PA` e ambos os perfis GNOME não têm execução registrada com a combinação completa desktop + servidor de áudio descrita na coluna.

## Ordem de desenvolvimento e gates de fase

Uma fase só fecha quando o gate de saída estiver comprovado em cada perfil exigido. O roadmap detalhado continua em `MIGRATION_ROADMAP.md`; esta tabela fixa a ordem e relaciona os requisitos estáveis.

| Fase | Ordem / escopo | Requisitos principais | Gate objetivo | Estado observado |
|---|---|---|---|---|
| **0 — Foundation** | Devices, permissões, lifecycle, diagnóstico e detecção automática. | `FND-*`, `LIN-*`, `QA-001..003` | Inventário passivo correto; permissões explícitas; seleção e liberação determinísticas; os quatro perfis Linux reconhecidos sem depender só de env vars; contratos por alvo e por perfil. | Parcial; detecção Linux composta e as quatro validações de perfil ainda faltam. |
| **1 — Áudio** | Captura e reprodução bidirecionais, clocks, buffers e processamento essencial. | `AUD-*`, `FND-004` | Microfone e saída ativos simultaneamente; áudio inteligível nos dois sentidos; formatos/canais e clock explícitos; sem crescimento de fila; AEC/feedback e recuperação aceitos conforme baseline medida. | Parcial no Mac e KDE+PipeWire; PulseAudio e Windows sem stream nativo. |
| **2 — Câmera e vídeo** | Captura local, preview, encoder/decoder, envio e render do vídeo recebido. | `CAM-*`, `VID-001..007` | Captura→encode→loopback/transport→decode→render com timestamps e ownership; fallback reportado; teste com câmera real nos alvos; frames perdidos e latência medidos. | Parcial local no Mac; Linux KDE+PipeWire completou câmera V4L2 e PipeWire→DMA-BUF `VkBuffer`→Vulkan compute→NV12→OpenH264 encode/decode; a saída ainda requer readback. Windows tem código de Source Reader/MFT mas sem captura física. Vídeo remoto pendente em todos. |
| **3 — Compartilhamento** | Tela, janela e áudio do sistema selecionados pelo usuário e enviados com consentimento. | `SHR-*`, `AUD-003`, `RTC-*` | Monitor/janela capturados, audio associado quando selecionado, surface/encoder enviados e lifecycle de picker/consentimento/revogação coberto. | Captura local parcial em Mac e KDE+PipeWire; Windows WGC implementado sem captura real; transmissão pendente. |
| **4 — Reuniões** | Múltiplos participantes, RTC/Teams e ciclo de vida de chamada. | `RTC-*`, `CALL-*`, `APP-001`, `QA-004` | Chamada individual e em grupo real; entrada/saída de participantes, controle de mídia, sincronização e recuperação; integração autorizada com signaling e aplicação. | Pendente na engine standalone. |
| **5 — Hardening do MVP** | Regressão, recuperação, sessões longas, compatibilidade e performance. | `FND-004`, `QA-002..007` | Suítes por OS/perfil, E2E, falhas/hotplug, soak e baseline com metas aprovadas; nenhum vazamento/recurso não limitado; gates MVP fechados nos seis ambientes. | Parcial: soak de preview Mac, recuperação PipeWire KDE/Wayland e provas locais; sem estabilidade de chamada. |
| **6 — Pós-MVP** | Otimizações e capacidade especializada, sem atrasar fluxos essenciais do MVP. | GPU/zero-copy avançado, playback HDR de conteúdo conhecido, DMA-BUF, mais codecs/perfis, efeitos e tooling. | Justificar por hardware/telemetria; provar cada import/export/sync; manter fallback funcional. | Captura HDR física P3/PQ ScreenCaptureKit→Metal passou no display XDR interno; PQ/HLG sintético passou no Metal. Playback de filme HDR e avaliação visual EDR ainda faltam; a importação DMA-BUF→Vulkan compute passou em uma rota V4L2/Intel, enquanto fences assíncronas de saída, multi-planar, codec/acelerador e outras otimizações seguem pendentes. |

### Baselines e critérios mensuráveis

Para o **MacBook Pro Mac16,1 / Apple M4**, há gates iniciais aprovados para C920 NV12 1080p→Metal e captura concorrente de cinco fluxos; métodos, valores e limites estão em `PERFORMANCE_BASELINE.md`. Esses gates concluem `QA-006` para o MVP standalone MAC no alcance explicitado. A matriz global continua parcial até que outros dispositivos, perfis Linux/Windows e RTC tenham baselines próprios; os limites do Mac não são universais. Não inferir limites entre perfis. Os critérios comuns continuam sendo filas/buffers limitados, contadores de drop/underrun/overflow, timestamps preservados e ausência de erro/leak em stop/restart.

## Catálogo atômico de requisitos

Cada ID é estável e deve continuar igual quando o texto ou a fase forem ajustados. O critério abaixo é compartilhado; o resultado e a evidência são independentes por ambiente nos ledgers a seguir. `P0` é gate do MVP, `P1` é hardening/compatibilidade necessária para o gate e `P2` é pós-MVP ou otimização avançada. `Dep.` aponta IDs que precisam estar resolvidos antes da feature. “Sem implementação” significa que a auditoria do workspace atual não encontrou adapter/fluxo para essa capacidade.

### Foundation e runtime Linux

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `FND-001` | 0 · P0 | Identificar OS/versão, arquitetura, sessão e capacidades sem iniciar streams; separar `Unknown`, anunciado, sondado, ativo e falho. | Core `media-core/src/capability.rs`; adapters `media-platform/src/{macos,linux,windows}.rs`; common `tests/common/capability_contracts.rs`; inventários específicos de OS. |
| `FND-002` | 0 · P0 · `FND-001` | Ler permissões sem prompt; solicitar consentimento somente por chamada explícita; representar não decidido, concedido, negado, restrito, cancelado e revogado; nunca contornar Portal/TCC/WGC consent. | macOS `macos/{camera,screen_capture,audio}.rs`; Linux `linux/screencast.rs`; Windows WGC. `tests/macos/permission_denial.rs` valida inventário sem prompt e recusa antes do start. TCC real foi alternado em tela, C920 e microfone: processo novo recusou start após revogação e recuperou frame/bloco após reconsentimento. No processo já autorizado, o microfone fecha o gate e para; câmera/tela mantiveram as sessões e status autorizado observados neste macOS. Essa semântica de sessão foi testada e documentada; não é uma prova de encerramento instantâneo. A Apple orienta reiniciar o app para habilitar ScreenCaptureKit após concessão ([documentação](https://developer.apple.com/documentation/screencapturekit/capturing-screen-content-in-macos?language=objc)). Estados `restricted`/cancelamento seguem cobertos pelos contratos sem hardware; evidências TCC em `evidence/macos/permission-revocation/`. |
| `FND-003` | 0 · P0 · `FND-001` | Enumerar input/output/câmeras/fontes compartilháveis, manter identificador estável, selecionar default/explicitamente e reportar ausência sem fallback silencioso. Estado ocupado e recuperação são cobertos por `CAM-003`/`FND-004`. | macOS `macos/{camera.rs,audio.rs,screen_capture.rs}`; Linux `linux.rs`, `linux/v4l2_capture.rs`; Windows `windows/media_foundation.rs`, `camera_capture.rs`; testes inventory/switch por OS. |
| `FND-004` | 0/5 · P0 · `FND-002..003` | Start/stop/cancel idempotentes; timeout de startup; cleanup após falha parcial; recuperação limitada e observável de desconexão/restart; reabrir recurso sem leak. | Core `media-core/src/session.rs`; adapters específicos; common `tests/common/lifecycle_contracts.rs`; testes `tests/macos/*lifecycle*`, `camera_queue_pressure_cleanup.rs`, Linux PipeWire recovery e Windows capture lifecycle. |
| `FND-005` | 0 · P0 · `FND-001..004` | Relatório inclui backend ativo, estágio de evidência, formato, dispositivo, permissão, falha original, métricas, cópias/readbacks e motivo de fallback; não inferir atividade de build/API anunciada. | `media-core/src/{capability.rs,metrics.rs}`; `media-platform/src/lib.rs::collect_host_report`; testes common capability e inventários. |
| `LIN-001` | 0 · P0 · `FND-001` | Detectar KDE/KWin, GNOME/Mutter, wlroots e desconhecido com conexão/protocolo e owner D-Bus; tratar owner ausente/timeout sem deduzir só de hint. | Modelo `media-platform/src/linux_model.rs`; probes `media-platform/src/linux.rs`; testes `tests/linux/{compositor_detection.rs,desktop_hints.rs,runtime_detection.rs}`. GNOME runtime ainda não auditado. |
| `LIN-002` | 0 · P0 · `LIN-001` | Distinguir Wayland, X11/Xorg, XWayland/misto, headless e variáveis contraditórias por probes ativos; registrar os eixos separadamente. | Modelo `media-platform/src/linux_model.rs`; probes `media-platform/src/linux.rs`; testes `tests/linux/{runtime_detection.rs,x11_extensions.rs,live_runtime_probe.rs}`. Runtime registrado é KDE Wayland/XWayland, não X11 puro. |
| `LIN-003` | 0 · P0 · `FND-001` | Detectar servidor/grafo efetivo e diferenciar PulseAudio real, `pipewire-pulse`, PipeWire nativo, ALSA e JACK; não iniciar daemon para fazê-lo passar. | Modelo `media-platform/src/linux_model.rs`; probes `media-platform/src/linux.rs`; testes `tests/linux/{audio_backend_detection.rs,runtime_detection.rs}`. Há probe Pulse, mas não adapter de stream PulseAudio. |
| `LIN-004` | 0/3 · P0 · `LIN-001..002` | Detectar serviço/interface/versão/backend Portal; abrir picker com consentimento; distinguir ausente, negado, cancelado, timeout, FD inválido e stream iniciado; respeitar Portal obrigatório em Wayland/XWayland. | Rota/modelo `media-platform/src/linux_model.rs`; adapter `media-platform/src/linux/screencast.rs`; testes `tests/linux/{screen_capture_route.rs,kde_wayland_pipewire/portal_backend.rs,portal_screen_capture.rs}`. |
| `LIN-005` | 0/3/5 · P0 · `LIN-004` | Conectar ao PipeWire, identificar core/registry/nodes, negociar formatos e tipos `MemPtr/MemFd/DmaBuf/MemId`; detectar node removido/restart e recuperar dentro de limite sem perder consentimento. | Modelo `media-platform/src/linux_model.rs`; adapters `media-platform/src/linux/{screencast.rs,video_capture.rs,audio_capture.rs,audio_playback.rs}`; testes em `tests/linux/kde_wayland_pipewire/`. DMA-BUF linear V4L2 e da source PipeWire foram importados como storage `VkBuffer`, processados por Vulkan compute e completaram encode/decode OpenH264 ([run-12](evidence/linux/kde_wayland_pipewire/2026-12-06/run-12.json), [run-18](evidence/linux/kde_wayland_pipewire/2026-12-06/run-18.json)); o readback para o encoder software permanece. `VkImage` YUYV/modifier 0, fence assíncrona e DMA-BUF direto do Portal de tela seguem pendentes. |
| `LIN-006` | 0/2 · P0 · `FND-003` | Distinguir `/dev` negado/vazio, nó sem captura, busy/removido; negociar formatos/stride; cobrir V4L2 single/multi-planar e política de cópia/fallback. | `media-platform/src/linux/v4l2_capture.rs`; `tests/linux/v4l2_capture.rs`; o adapter implementa os workers single-planar e multi-planar com MMAP/leases e metadados por plano; contratos cobrem layouts, offsets e limites ([run-39](evidence/linux/kde_wayland_pipewire/2026-12-06/run-39.json)). Captura física usa single-planar MMAP; teste concorrente recusou a segunda sessão como `DeviceBusy` e confirmou reabertura após cleanup ([run-24](evidence/linux/kde_wayland_pipewire/2026-12-06/run-24.json)). Falta dispositivo multi-planar para exercício físico. |
| `LIN-007` | 0/2/5 · P1 · `FND-001` | Inventariar GPU/vendor/API/driver; testar import de formato/modifier e sincronização por device; distinguir software renderer de hardware ativo; validar fallback por incapacidade real. | Probe `media-platform/src/linux.rs`; política/modelo `media-platform/src/linux_model.rs`; testes `tests/linux/{gpu_vendor_detection.rs,vulkan_extensions.rs}`. Vulkan compute real e import V4L2 DMA-BUF storage-buffer foram exercitados na Intel; o suporte a `VkImage` YUYV/modifier 0, outros modifiers e fences assíncronas não foi provado. |
| `LIN-008` | 0 · P0 · `LIN-001..007` | Selecionar automaticamente um dos quatro perfis KDE/GNOME + Pulse/PipeWire usando fontes independentes; casos híbridos/ambíguos resultam em estado explícito; testes isolados para os quatro perfis e para contradições. | `select_linux_media_profile` combina evidência de compositor/sessão e identidade do servidor, rejeita contradições e tem fixtures para os quatro perfis em `tests/linux/runtime_detection.rs`. Runtime real registrado só confirma KDE + PipeWire; os outros três perfis não têm validação de host. |

### Audio Engine

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `AUD-001` | 1 · P0 · `FND-002..004` | Capturar microfone em dispositivo selecionado; entregar blocos bounded com sample rate, canais, sequência e timestamp; stop/restart e permissão verificáveis. | macOS `media-platform/src/macos/audio/{capture.rs}`; Linux `linux/audio_capture.rs` (PipeWire); Windows sem adapter de áudio. Testes Mac `audio_capture_lifecycle.rs`, `audio_acoustic_loopback.rs`; Linux `kde_wayland_pipewire/pipewire_audio_capture.rs`. |
| `AUD-002` | 1 · P0 · `FND-003..004` | Reproduzir áudio remoto por endpoint; callback realtime sem alocação/bloqueio; underflow explícito e mute/stop seguros. | macOS `macos/audio/playback.rs`; Linux `linux/audio_playback.rs` (PipeWire); Windows sem adapter. Testes `audio_playback_lifecycle.rs`, Linux `pipewire_audio_playback.rs`. |
| `AUD-003` | 3 · P0 · `FND-002` | Capturar loopback/áudio de sistema apenas com consentimento; selecionar fonte/monitor e sincronizar com vídeo compartilhado; stop e revogação observáveis. | macOS `macos/audio/system_capture.rs`; Linux `linux/audio_capture.rs` (monitor PipeWire); Windows sem WASAPI loopback. `ScreenSharingService::start_capture_with_system_audio` coordena ownership e sincronização; o soak físico KDE/PW de tela+sink durou 15 min com skew máximo de 221 ms ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). Revogação real durante a captura e lifecycle de perda de endpoint continuam pendentes. |
| `AUD-004` | 1 · P0 · `AUD-001..002` | Negociar e reportar formato, taxa e canais; conversões e resampling explícitos; limitar pools e medir conversão; não assumir que todo dispositivo entrega F32 igual. | Core `media-core/src/audio.rs` expõe `AudioFormatConverter`, com resampling linear e conversão de canais em buffer limitado fornecido pelo chamador, sem alocação na função. Testes comuns `audio_contracts.rs`; teste físico Mac mediu o caso 48 kHz estéreo→44,1 kHz estéreo em 68 blocos por ciclo. Linux PipeWire já entrega F32; Windows não tem adapter de áudio. |
| `AUD-005` | 1/4 · P0 · `AUD-001..002` | Misturar tracks de participantes; mute/unmute, ganho/volume, escolha default e troca de dispositivos durante sessão; impedir feedback e limpar rotas antigas. | Não há mixer/roteamento de chamada no workspace standalone. Os sinks Mac/PipeWire são blocos/streams locais. Sem testes de call mix. |
| `AUD-006` | 1 · P0 · `AUD-001..005` | AEC usa referência alinhada ao playout; NR/AGC são opcionais e medidos; provar redução de eco sem degradar voz; feedback controlado. | Não implementado em `media-core`/adapters. Sem testes AEC/NR/AGC. |
| `AUD-007` | 1/4 · P0 · `RTC-001..002` | Negociar codec de áudio e encode/decode de frames/packets para o transporte; fallback por capability e métricas de perdas/latência. | `media-core/src/codec.rs` trata codecs de vídeo, não codec de áudio; nenhum adapter audio codec/RTC encontrado. |
| `AUD-008` | 1/5 · P0 · `AUD-001..004` | Preservar/normalizar clocks; medir skew, jitter, latência, underrun/overrun; soak e reconnect não causam fila ilimitada nem desvio progressivo. | Core audio/frame e clocks macOS em `macos/clock.rs`; PipeWire timestamps. Teste Mac `media_clock_synchronization.rs`; Linux `pipewire_audio_recovery.rs`. O ensaio Mac mede 10 s/200 amostras (mediana 36 ms, p95 63 ms, drift −49 ms); no Linux, tela+sink passou soak de 15 min com skew máximo de 221 ms ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). Baseline de release, troca de endpoint e recovery após perda física da origem ainda estão pendentes. |

### Camera Engine

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `CAM-001` | 0/2 · P0 · `FND-002..003` | Enumerar câmera por ID estável, ler e pedir permissão explicitamente, selecionar sem fallback silencioso e distinguir ausência/denial. | macOS `macos/camera.rs`; Linux `linux/v4l2_capture.rs`; Windows `windows/media_foundation/camera_capture.rs`. Testes Mac inventory/lifecycle, Linux V4L2, Windows MF inventory/camera. |
| `CAM-002` | 2 · P0 · `CAM-001` | Iniciar captura nativa e negociar resolução, FPS e pixel format; entregar metadata real e restaurar estado anterior ou falhar claramente. | macOS AVFoundation cobriu 120 capturas de modos/FPS em três dispositivos. Linux V4L2 single-planar e PipeWire entregaram frames reais; V4L2 restaura modo/FPS, e os workers multi-planar têm contratos de layout/payload, mas ainda não foram exercitados em câmera multi-planar física. Windows Source Reader está implementado, sem stream físico validado. Ver testes por plataforma e `TEST_MATRIX.md`. |
| `CAM-003` | 2/5 · P0 · `CAM-002` | Trocar câmera; validar removível/ausente/busy/hotplug, desconexão, falha após configuração parcial, cleanup e redescoberta sem processo preso. | **macOS validado** por testes físicos dedicados: troca de câmeras; ID ausente sem fallback; concorrência de captura; USB unplug com `DeviceDisconnected` e remoção do inventário; redescoberta/reabertura após reconectar; cleanup após pressão de fila; falha injetada após lease de modo alternativo com restauração de formato/FPS e dois frames após reabrir. A repetição adicional que combina USB hotplug e lease ativa está compilada, mas ainda aguarda evento físico; o ramo exclusivo `DeviceBusy` não ocorreu porque AVFoundation permitiu concorrência com Photo Booth. Linux hotplug pendente; Windows stream físico pendente. Ver `TEST_MATRIX.md` e evidências em `evidence/macos/camera-usb-hotplug/` e `evidence/macos/camera-partial-startup-cleanup/`.
| `CAM-004` | 2 · P0 · `CAM-002` | Preview nativo diagnóstico segue surface GPU; resize/HiDPI/oclusão e fechamento não alteram caminho headless. Não é UI do produto. | Mac AppKit/CAMetalLayer via `media-engine-lab/src/macos_preview.rs`; `tests/macos/preview_window_lifecycle.rs`; sem presenter de produto Windows/Linux. |
| `CAM-005` | 2 · P1 · `CAM-002` | Reportar timestamps, orientação/espelhamento e colorimetria reais; preservar ownership/lifetime; validar frames após mudança de formato/dispositivo. | O Mac fixa rotação de captura em 0° e desativa espelhamento no `AVCaptureConnection`; `NativeFrameResource` carrega o transform sem copiar a surface. `video_frame_contracts.rs` cobre o contrato comum e `macos_camera_frame_transform.rs` validou três frames por cada câmera externa conectada, em BGRA8 e NV12; colorimetria ausente permanece `Unknown` ([evidência](evidence/macos/camera-frame-metadata/2026-12-03/run-01.json)). Runtime Linux/Windows continua sem validação nesta fase. |
| `CAM-006` | 2 · P0 · `VID-002..003` | Encadear surface da câmera ao processador/encoder sem readback oculto; manter referência até fence/consumer terminar; medir import/cópias. | Mac AVFoundation→Metal→VideoToolbox passou localmente. Windows preserva IMFSample/D3D identity mas não provou pipeline GPU. Linux V4L2 e PipeWire→DMA-BUF storage `VkBuffer`→Vulkan compute→NV12→OpenH264 encode/decode passaram; a origem não teve CPU read/row-pack/upload, mas a saída ainda volta à CPU para o encoder software ([run-12](evidence/linux/kde_wayland_pipewire/2026-12-06/run-12.json), [run-18](evidence/linux/kde_wayland_pipewire/2026-12-06/run-18.json)). O lease fica retido até a fence síncrona completar; integração GPU-residente ao encoder continua pendente. |

### Video Engine

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `VID-001` | 2/5 · P0 · `CAM-002` | Pools/filas limitados, pacing e drop policy explícita, metadata/clock por frame, contagem de drops/backpressure e liberação fora de callbacks realtime. | Core `frame.rs`, `video_queue.rs`, `metrics.rs`; adapters Mac/Linux/Windows. Testes `tests/common/{video_frame_contracts.rs,video_queue_contracts.rs}` e pipelines por OS. |
| `VID-002` | 2/6 · P0 · `VID-001` | Importar/proc. surfaces nativas em GPU quando compatível; conversions/cor/HDR/fallback documentados; contabilizar CPU copy/readback/blit; provar sync e device identity. | Mac Metal `macos/{metal_import.rs,metal_process.rs}`; Linux Vulkan storage-buffer DMA-BUF import e compute passaram para V4L2 linear single-plane na Intel, com readback de saída explícito; Windows D3D11 surfaces em WGC/MF, sem renderer/compositor. Tests Mac Metal/P010/HDR, Linux Vulkan, Windows graphics capture contracts. |
| `VID-003` | 2 · P0 · `CAM-006` | Encode H.264 e profiles exigidos por capacidade real; reportar uso de hardware e software fallback; bounded output/parameter sets e failure/reconfigure testados. | Mac `macos/video_toolbox.rs` com hardware confirmado neste M4; Windows MFT H.264 software validado. Linux tem adapters FFmpeg para NVENC/VA-API/Vulkan Video e fallback OpenH264; no host atual o fallback codificou frames reais após Vulkan compute. NVENC/VA-API/Vulkan Video não iniciaram encode acelerado; política `PreferHardware`/`RequireHardware` e roundtrip software têm testes ([run-20](evidence/linux/kde_wayland_pipewire/2026-12-06/run-20.json)). |
| `VID-004` | 2 · P0 · `VID-001` | Decode stream negotiated para frame nativo; confirmar aceleração real/fallback, output formats e release; long session/reconfigure cobridos. | Mac `macos/video_toolbox_decoder.rs` hardware H.264/HEVC; Windows MFT software H.264 validado. Linux OpenH264 decodificou os frames do roundtrip físico V4L2/PipeWire; NVDEC/Vulkan Video por hardware não estão disponíveis neste host ([run-12](evidence/linux/kde_wayland_pipewire/2026-12-06/run-12.json), [run-18](evidence/linux/kde_wayland_pipewire/2026-12-06/run-18.json)). Long soak de codec e renegociação continuam pendentes. |
| `VID-005` | 2/4 · P0 · `RTC-001..002`, `VID-004` | Receber fluxo remoto, decodificar e apresentar pixels em surface nativa, medindo frame loss/latência; fluxo loopback não rotulado como remoto. | Sem receptor/transporte RTC em `native-media-engine`; `media-engine-lab` não recebe vídeo de peer. |
| `VID-006` | 2/4 · P0 · `VID-002`, `VID-005` | Renderizar preview e múltiplos streams independentes em layout; resize, HiDPI e sincronização de surfaces/participant lifecycle cobertos. | Mac `metal_process.rs` aceita composição até nove tiles; Linux tem preview WGPU e composição Vulkan de tiles NV12 sintéticos, validados pixel a pixel. Composição de múltiplas fontes físicas independentes, apresentação GPU no perfil e sincronização de tracks continuam pendentes; Windows compositor não foi validado. |
| `VID-007` | 2/4/5 · P1 · `RTC-002`, `VID-001` | Adaptar bitrate/resolução/FPS a congestionamento; keyframes e renegociação propagam sem quebrar frame pacing ou sincronização. | Não há controle adaptativo nem feedback RTC no workspace. Sem teste de congestionamento/renegociação. |

### Screen Sharing

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `SHR-001` | 0/3 · P0 · `FND-002` | Enumerar/select monitor, window ou app conforme OS; consentimento, cancelamento, permissão/revogação e ID do alvo observáveis; não selecionar sem consentimento. | Mac ScreenCaptureKit/AppKit picker; Linux Portal; Windows WGC monitor/window API. Tests Mac `screen_content_picker.rs`, Linux `portal_screen_capture.rs`, Windows `graphics_capture.rs`. |
| `SHR-002` | 3 · P0 · `SHR-001` | Capturar monitor real em frames limitados, preservar timestamps/surface e parar/recuperar; validar escala/resolução e bloqueio/tela indisponível. | Mac ScreenCaptureKit real→Metal; KDE/PW Portal capturou o monitor interno por MemFd, com frames/PTS reais. Soak de janela+áudio passou 15 min; Portal recovery após restart do PipeWire foi validado. WGC Windows implementado, sem frame real. |
| `SHR-003` | 3 · P0 · `SHR-001` | Capturar janela/app permitidos e entregar frame do source/alvo real; lifecycle ao fechar/ocultar/mover é critério de `SHR-004`. | Mac `screen_capture.rs`/AppKit harness validado para window e app; Linux Portal entregou frames reais da seleção `Window` e a janela Firefox participou do soak A/V; fechar/mover/ocultar a janela durante stream ainda não foi validado ([run-21](evidence/linux/kde_wayland_pipewire/2026-12-05/run-21.json), [run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). WGC Windows implementado sem captura real. |
| `SHR-004` | 3/5 · P1 · `SHR-002..003` | Cobrir cursor, FPS, resize, escala/DPI, monitor change, pause/resume, target Closed e perda da source. | Mac tem provas físicas de resize, HiDPI, hotplug e fechamento. Linux Portal pause/resume preservou consentimento; o adapter observa `Session.Closed` e termina sem reabrir picker. Sinal/recovery estão cobertos por contrato e Portal restart foi exercitado; fechar a janela escolhida, revogação real e hotplug de monitor continuam pendentes neste host. Windows WGC lida com Closed/frame pool, sem sessão real. |
| `SHR-005` | 3 · P0 · `AUD-003`, `AUD-008` | Se selecionado, enviar áudio do sistema com stream de tela e timestamps alinhados; respeitar mute e consentimento independente. | Mac `ScreenSharingService::start_capture_with_system_audio` gerencia ScreenCaptureKit e CoreAudio process tap. Linux tem o mesmo service de coordenação; o soak físico KDE/PW capturou janela Firefox e monitor de sink por 15 min com skew máximo de 221 ms e filas/leases limpos ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). Mute/consentimento independente, revogação real e transmissão RTC permanecem pendentes; Windows WASAPI ausente. |
| `SHR-006` | 3/4 · P0 · `RTC-001..002`, `SHR-002..005` | Encodar e transmitir screen/window/audio tracks, aceitar stop/revoke/reconnect e não rotular captura local como compartilhamento remoto concluído. | Sem envio RTC no workspace standalone. |

### RTC, aplicação e chamadas

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `RTC-001` | 2/4 · P0 | Selecionar/encaixar transport RTC maduro para mídia bidirecional; definir fronteira de frame/packet sem base64/WebView nem reimplementação de protocolo sem justificativa. | Sem dependência ou módulo RTC no workspace. Decisão/POC descrita em `DECISIONS.md` e `TEAMS_INTEROPERABILITY.md`, ainda aberta. |
| `RTC-002` | 4 · P0 · `RTC-001`, `AUD-007`, `VID-003..005` | Negociar codecs/profiles, RTP/RTCP ou abstração do transporte escolhido, ICE/TURN, jitter/loss, congestion, keyframe, reconfigure e reconnect; medir o que o transporte expõe. | Nenhum fluxo ou teste RTC no workspace. Não presumir contrato privado Teams a partir de Graph ou strings isoladas. |
| `RTC-003` | 4 · P0 · `RTC-001`, `AUD-008`, `VID-006` | Sincronizar clocks e render de várias tracks/participantes; recuperar uma track sem parar as outras e limpar estado ao sair participante. | Clocks locais Mac e PipeWire existem; sem mídia de peer ou sincronização de vários participantes. |
| `RTC-004` | 4 · P0 · `RTC-001..003` | Validar interoperabilidade com chamadas/reuniões Teams reais e fluxos de signaling existentes mediante contrato e teste autorizados. | Engine standalone não implementa signaling/compatibilidade Teams. `TEAMS_INTEROPERABILITY.md` é o gate de pesquisa/interop posterior. |
| `APP-001` | 4 · P0 · `RTC-004` | Integrar control plane ao SuperiorTeams/Tauri sem frames brutos em IPC; definir ownership e lifecycle de surface nativa em cada OS e regressão com janelas reais. | Proibido/fora do workspace standalone atual; futuro adapter host separado. Sem integração no app. |
| `CALL-001` | 4 · P0 · `RTC-001..004` | Completar pré-ingresso, iniciar, aceitar/recusar e encerrar chamada individual e reunião; cancelamento e falhas recuperáveis. | Não há lifecycle de chamada no workspace. |
| `CALL-002` | 4 · P0 · `RTC-002..003`, `VID-005..006` | Participantes entram/saem; tracks remotas de áudio/vídeo aparecem, são compostas e removidas; escalar e medir chamadas em grupo. | Compositor local Mac não é prova de participantes; sem peers/track map. |
| `CALL-003` | 4 · P0 · `CALL-001` | Controlar mic/câmera, mute, seleção de devices, compartilhar tela/áudio simultaneamente e trocar recursos sem encerrar a reunião. | APIs locais existem em partes no Mac; sem controles/lifecycle de chamada. |
| `CALL-004` | 4/5 · P0 · `FND-004`, `CALL-001` | Leave/reconnect/rejoin e segunda chamada libertam todos os devices, streams, buffers, codecs, workers e surfaces; lifecycle repetido/soak sem leak. | Sem chamada; liberação local testada apenas por adapters específicos. |

### Testes, confiabilidade e desempenho

| ID | Fase / prioridade / dep. | Critério de aceite | Código atual / testes e evidências |
|---|---|---|---|
| `QA-001` | 0 · P0 · `FND-*` | Contratos comuns cobrem sucesso, limites, permissão, timeout, overflow, stop, erro e recuperação sem hardware e rodam em cada target suportado. | `tests/common/` e `tests/Cargo.toml`; cobertura Core Mac registrada em `TEST_MATRIX.md`; branches Linux restantes são explícitos. |
| `QA-002` | 0..5 · P0 · todos | Testes nativos externos provam API ativa, stream/hardware quando necessário; output identifica compile, probe, synthetic, live e hardware; opt-in físico tem timeout/retry/consent claro. | Arquivos `tests/{macos,linux,windows}/`; exemplos detalhados em `TEST_MATRIX.md`. |
| `QA-003` | 0/5 · P0 · `LIN-001..008` | Suites e evidências independentes para KDE+PulseAudio, KDE+PipeWire, GNOME+PulseAudio e GNOME+PipeWire; subdividir casos Wayland, X11 e híbridos; mesma taxonomia e cobertura em cada. | Existem modelos `tests/linux/*.rs` e a árvore física `tests/linux/kde_wayland_pipewire/`; diretórios/execuções dos outros três perfis ainda faltam. |
| `QA-004` | 4/5 · P0 · `RTC-*`, `CALL-*` | E2E autorizado cobre chamada 1:1 e grupo, áudio/vídeo em ambos sentidos, mudança de device, sharing e recovery no app/RTC integrado. | Sem teste end-to-end de peer ou Teams no workspace atual. |
| `QA-005` | 5 · P0 · `FND-004` | Soak/repetição/recovery em cada ambiente; medir bounded memory, handles, queues, restart e crash-free lifecycle; cobrir os defeitos pendentes por device/OS. | MAC standalone: soaks de 30 min da C920 e dos cinco fluxos; falhas parciais e pressão de fila em três execuções seriais; denied-start/recovery TCC nos três recursos; revogação ativa de microfone; e recovery de hotplug de display com câmera, microfone, ScreenCaptureKit, process tap e playback ([evidência](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-display-hotplug-run-01.json)). Câmera/tela persistiram durante a janela TCC-off do processo já autorizado; processos novos foram negados e recuperados após consentimento, comportamento validado e documentado em `FND-002`. O escopo MAC standalone está concluído; outros OS e estabilidade RTC seguem independentes. |
| `QA-006` | 5/6 · P0 · `QA-002`, `VID-*`, `AUD-*` | Baseline repetível por ambiente de latência A/V/screen, CPU/GPU/RAM, drops/jitter e recuperação; valores medidos precedem aprovação de limites; publicar config e artefatos. | MAC standalone: baseline repetível C920 1080p NV12/Metal e cinco fluxos concorrentes de captura/drenagem, além dos soaks de 30 min, publicados em `PERFORMANCE_BASELINE.md`. Gates host-specific de FPS, skew, CPU, RSS, perdas e stop/reopen foram aprovados para esses perfis. Compute concorrente não recebeu gate e não é critério adicional deste MVP. A baseline Linux continua exploratória, sem limites aprovados; outros dispositivos, RTC e demais OS exigem baselines independentes. Não há limites universais de produto aprovados. |
| `QA-007` | 5 · P0 · `QA-001..006` | CI/runner compila, formata, testa e linta macOS, Windows e Linux; Linux executa os quatro perfis onde jobs/VMs existirem; hardware/manual fica como gate separado. | Existe `.github/workflows/native-media-engine-linux.yml`; seus comandos passaram localmente em Fedora e Ubuntu limpos. A execução hospedada ainda está pendente; os outros perfis/targets requerem runners próprios. |

## Checklists independentes por ambiente

Os critérios são os IDs do catálogo acima. A atribuição de estado vale somente para o alvo indicado. O identificador deve ser movido de estado individualmente ao surgir nova prova; não propagar automaticamente a conclusão de um SO, desktop, servidor de áudio ou GPU para outro.

### Windows 11 (`WIN`)

Host ARM64 Windows 11 Pro em VM VMware. A validação registrada inclui build/testes no host, inventário Media Foundation, roundtrip sintético H.264 via MFT software e probe WGC; nenhum fluxo de câmera ou captura de tela real foi iniciado. MFTs observados indicaram `hardware=false`.

| Área | Estado por ID | Evidência / pendência neste alvo |
|---|---|---|
| Foundation | `FND-001=V`; `FND-002=I`; `FND-003=P`; `FND-004=I`; `FND-005=V` | Inventário MF e dados host passam; API de seleção/captura Source Reader existe, mas sem câmera ativa. Permissão e recuperação física continuam pendentes. |
| Linux runtime | `LIN-001..008=N/A` | Requisitos específicos de runtime Linux não se aplicam ao host Windows. |
| Áudio | `AUD-001..008=T` | Nenhum adapter WASAPI/capture/playback/loopback encontrado. |
| Câmera | `CAM-001=P`; `CAM-002=I`; `CAM-003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=I` | Inventário enumerou câmera e Source Reader está implementado; falta capturar dispositivo real, validar lifecycle e conectar D3D/encoder. |
| Vídeo | `VID-001=I`; `VID-002=I`; `VID-003=I`; `VID-004=I`; `VID-005..007=T` | MFT H.264 software fez roundtrip sintético; seleção HW e sessions MFT existem sem prova de aceleração. D3D surface WGC não é compositor nem vídeo remoto. |
| Compartilhamento | `SHR-001..004=I`; `SHR-005..006=T` | WGC monitor/janela implementado; `IsSupported=true`, captura real ignorada por consentimento/sessão interativa. Sem WASAPI e sem envio RTC. |
| RTC | `RTC-001..004=T` | Sem transport/negociação/recepção de peer. |
| Qualidade | `QA-001=V`; `QA-002=P`; `QA-003=N/A`; `QA-004=T`; `QA-005=I`; `QA-006=T`; `QA-007=T` | Suíte workspace no host passou e MF/MFT/probe WGC foram exercitados; câmera/WGC reais, call E2E, baseline de performance e CI seguem ausentes. Detalhes em `README.md`, `PLATFORM_CAPABILITIES.md` e `TEST_MATRIX.md`. |

### macOS (`MAC`)

Este é o foco atual D-019. Evidência física cobre o MacBook Pro Apple M4 e os devices disponíveis; os estados abaixo não generalizam para outros modelos, versões, permissões ou displays.

| Área | Estado por ID | Evidência / pendência neste alvo |
|---|---|---|
| Foundation | `FND-001=V`; `FND-002=V`; `FND-003=V`; `FND-004=V`; `FND-005=V` | TCC real foi revogado e verificado em processos novos: câmera/tela/microfone recusaram start e recuperaram após reconsentimento. A captura ativa de microfone fecha o gate antes de `AudioUnitRender`, para a AudioUnit e descarta blocos pendentes. No mesmo processo, câmera/tela continuaram enquanto a autorização consultada permaneceu autorizada; esse resultado foi exercitado e está explícito como limite de sessão do macOS, não como ausência de teste. Falhas parciais e reopen passaram três vezes por adapter; repetição `release` atual passou ([evidências TCC](evidence/macos/permission-revocation/2026-12-04/), [cleanup](evidence/macos/recovery-cleanup-repetitions/2026-12-04/run-03.json)). |
| Linux runtime | `LIN-001..008=N/A` | Requisitos específicos de runtime Linux não se aplicam ao Mac; modelos Linux executados no Mac continuam sendo fixtures, não runtime. |
| Áudio | `AUD-001=P`; `AUD-002=P`; `AUD-003=P`; `AUD-004=P`; `AUD-005..007=T`; `AUD-008=P` | Microfone e playback passaram no loopback acústico. A nova composição `ScreenSharingService` + CoreAudio process tap + AudioQueue playback passou fisicamente por dois ciclos; 48 kHz estéreo de captura foi convertido para 44,1 kHz estéreo em 68 blocos por ciclo. Os dois streams usam host monotonic nanoseconds; skew do timestamp mais próximo entre fluxos teve mediana 8,5–8,7 ms e p95 16,2 ms, sem fallback, overflow de fila ou starvation, e cleanup limpo ([evidência](evidence/macos/screen-share-system-audio/2026-12-03/run-01.json)). O playback registrou dois callbacks silenciosos durante startup. Faltam rotas/mixer por participante, AEC/NR/AGC, codec de áudio, latência ponta a ponta, outros endpoints e soak/reconnect prolongados; esses limites mantêm os IDs globais parciais. |
| Câmera | `CAM-001=P`; `CAM-002=V`; `CAM-003=V`; `CAM-004=V`; `CAM-005=V`; `CAM-006=V` | 120 capturas modo/FPS em três câmeras, alternância entre cada dispositivo, ID obsoleto sem fallback, fila cheia com reopen, concorrência entre processos, preview Metal e pipeline câmera→GPU/VideoToolbox foram exercitados. Em 03/12, a remoção USB da C920 durante streaming foi detectada pelo IOKit: `DeviceDisconnected`, ID ausente e abertura por ID ausente recusada; após reconectar, o lab capturou 105 frames em 5 s. A falha pós-lease foi injetada depois de selecionar `160x90 yuvs`; formato/FPS foram restaurados e a câmera reabriu com dois frames nativos ([evidência](evidence/macos/camera-partial-startup-cleanup/2026-12-03/run-01.json)). A captura concorrente com Photo Booth também passou. Uma execução integrada adicional, que combina USB hotplug e lease ativa, segue pendente; o ramo exclusivo `DeviceBusy` não ocorreu neste hardware ([tentativa sem evento](evidence/macos/camera-usb-hotplug/2026-12-03/run-02.json)). `macos_camera_frame_transform.rs` validou metadata em três frames por câmera nas duas webcams externas; uma câmera integrada permaneceu suspensa ([evidência](evidence/macos/camera-frame-metadata/2026-12-03/run-01.json)). |
| Vídeo | `VID-001=V`; `VID-002=V`; `VID-003=V`; `VID-004=V`; `VID-005=T`; `VID-006=P`; `VID-007=T` | Filas/import Metal/conversão e composição multi-tile passaram; VideoToolbox H.264/HEVC acelerado foi confirmado neste Mac. Captura física HDR ScreenCaptureKit passou nos presets Canonical/Local no display Liquid Retina XDR interno: P010 full 10-bit, Display P3/PQ, sem rejeições, importação IOSurface→Metal e dois tone maps; fixtures Display P3/BT.2020 com PQ/HLG preservaram ordem e neutralidade dos pixels. Conteúdo de filme HDR, metadata HLG física e luminância visual ainda não foram ensaiados. Composição não recebe participantes independentes; vídeo remoto, adaptação de rede e renegociação não existem. |
| Compartilhamento | `SHR-001=P`; `SHR-002=V`; `SHR-003=V`; `SHR-004=V`; `SHR-005=P`; `SHR-006=T` | Picker de display/janela/app, captura ScreenCaptureKit→Metal, pause/resume e mudança entre displays passaram. Em 04/12, a captura ativa do DELL P2219H 1920×1080 detectou remoção física: 391 frames antes, zero depois, `stream_failures=1`, resume terminal e stop limpo ([evidência](evidence/macos/screen-display-hotplug/2026-12-04/run-02.json)). Janela controlada: 172 frames a 22,53 FPS, cursor visível, alvo fechado removido do inventário e ID antigo recusado; 3 frames finais drenados em 90 ms, stop limpo ([evidência](evidence/macos/screen-window-lifecycle/2026-12-04/run-01.json)). `SHR-005` compõe tela e tap CoreAudio em dois ciclos ([evidência](evidence/macos/screen-share-system-audio/2026-12-03/run-01.json)); envio RTC e controles integrados ainda faltam. |
| RTC | `RTC-001..004=T` | Nenhum transporte, SDP/ICE/RTP, recepção ou interop Teams implementado na engine. |
| Qualidade | `QA-001=V`; `QA-002=V`; `QA-003=N/A`; `QA-004=T`; `QA-005=V`; `QA-006=V`; `QA-007=T` | No escopo standalone Mac: testes de API nativa e fault injection passaram; soaks de 30 min C920 e cinco fluxos passaram; três execuções `release` com dois ciclos cada formam a baseline concorrente, com gates host-specific aprovados para FPS, skew, CPU, RSS, perdas e cleanup (`PERFORMANCE_BASELINE.md`). Os limites não abrangem outros devices, compute Metal concorrente, energia/termal ou RTC. CI multiplataforma e chamadas permanecem fora deste aceite e seguem no ledger global. Evidências em `TEST_MATRIX.md`, `PERFORMANCE_BASELINE.md`, `evidence/macos/`.

### Linux KDE + PulseAudio (`KDE PA`)

Perfil só vale quando o servidor de áudio é PulseAudio nativo. A sessão Fedora documentada era KDE/Wayland + PipeWire; não usar aquela execução como evidência deste perfil. Nenhum runtime KDE+PulseAudio real está registrado.

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001..002=I`; `FND-003..005=I` | Detectors/relatórios e contratos existem, mas não foram executados juntos em KDE+PulseAudio real. |
| Detecção Linux | `LIN-001..007=I`; `LIN-008=P` | Modelos identificam compositor, sessão, Portal, servidores, V4L2 e GPU; execução KDE+PipeWire não transfere evidência ao perfil Pulse. Existe seleção de servidor de áudio, falta selecionar e validar perfil composto automaticamente. |
| Áudio | `AUD-001..008=T` | Não há adapter de captura/reprodução PulseAudio; teste de protocolo/servidor não substitui streams de entrada/saída. |
| Câmera | `CAM-001=I`; `CAM-002=I`; `CAM-003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=T` | V4L2 single-planar/MMAP está no adapter, mas nenhuma câmera foi validada neste perfil. |
| Vídeo | `VID-001=I`; `VID-002..007=T` | Filas e captura CPU existem; falta GPU import, codec ativo, remoto, compositor e adaptação. |
| Compartilhamento | `SHR-001..004=I`; `SHR-005..006=T` | Código Portal/PipeWire existe, mas picker/captura não foi exercitado sob servidor PulseAudio nativo; áudio local e transmissão ausentes. |
| RTC | `RTC-001..004=T` | Sem transporte/peer/Teams. |
| Qualidade | `QA-001=V`; `QA-002=I`; `QA-003=I`; `QA-004=T`; `QA-005=I`; `QA-006=I`; `QA-007=T` | Contratos comuns foram executados em Linux; não há suíte/runtime deste perfil, E2E, baseline ou CI. Criar e executar `tests/linux/kde_pulseaudio/`. |

### Linux KDE + PipeWire (`KDE PW`)

Execução atual: Fedora 45 x86_64, KDE Plasma/KWin Wayland + XWayland, PipeWire 1.6.12, Portal KDE v6, Intel Iris Xe e NVIDIA MX450/driver 620.73.04. A VM Fedora arm64 com llvmpipe permanece como evidência histórica separada.

Revalidação de 06/12: depois de tornar imprevisível o `handle_token` do Camera Portal e seguir handles retornados por Portals antigos, a suíte locked/all-targets passou com 258 aprovados, zero falhas e 28 ignorados em 107 alvos; os 11 contratos de permissão, fmt, Clippy estrito e build Release também passaram ([run-54](evidence/linux/kde_wayland_pipewire/2026-12-06/run-54.json)). A enumeração Vulkan encontrou devices lógicos na MX450 e Iris Xe, mas NVENC, VA-API e Vulkan Video não abriram encode H.264 neste host; OpenH264 permanece como fallback ([run-52](evidence/linux/kde_wayland_pipewire/2026-12-06/run-52.json)). Run-50 confirma que o seletor KDE mostrou Firefox e expirou sem seleção ou captura nova; o soak A/V aprovado continua sendo run-61 ([run-50](evidence/linux/kde_wayland_pipewire/2026-12-06/run-50.json), [run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)).

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001=V`; `FND-002=P`; `FND-003=P`; `FND-004=P`; `FND-005=V` | Perfil, devices e métricas são identificados. O Camera Portal retornou `Cancelled` sem remote nem frames ([run-22](evidence/linux/kde_wayland_pipewire/2026-12-06/run-22.json)); o modelo separa grant, negação do remote, cancelamento, restrição e falha. O handle de permissão agora aceita cancelamento explícito e fecha o Request Portal em timeout/cancelamento; dez testes de contrato e a suíte workspace passaram ([run-49](evidence/linux/kde_wayland_pipewire/2026-12-06/run-49.json)). Grant/captura e revogação em stream ativo ainda precisam de ensaio consentido.
| Detecção Linux | `LIN-001=V`; `LIN-002=V`; `LIN-003=V`; `LIN-004=P`; `LIN-005=P`; `LIN-006=P`; `LIN-007=P`; `LIN-008=V` | KWin, Wayland/XWayland, PipeWire/pipewire-pulse e `kde_pipewire` foram detectados no host. ScreenCast Portal selecionou monitor e janela em execuções anteriores; cancelamento/negação ScreenCast, remoção física de node e hotplug externo seguem pendentes.
| Áudio | `AUD-001=P`; `AUD-002=P`; `AUD-003=P`; `AUD-004=P`; `AUD-005..007=T`; `AUD-008=P` | Mic, playback e monitor de sink passaram testes físicos; o soak Portal + áudio do sink durou 15 min com 32.929 frames, 21.161 blocos, skew máximo de 221 ms e cleanup equilibrado ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). AEC/NR/AGC, revogação real e troca de endpoint não foram comprovados.
| Câmera | `CAM-001=P`; `CAM-002=P`; `CAM-003=P`; `CAM-004=P`; `CAM-005=P`; `CAM-006=P` | A webcam integrada entregou frames V4L2 e PipeWire. Dois frames PipeWire passaram DMA-BUF→Vulkan compute→NV12→H.264 OpenH264 encode/decode ([run-18](evidence/linux/kde_wayland_pipewire/2026-12-06/run-18.json)). A segunda sessão simultânea foi recusada como `DeviceBusy`; após cleanup, `/dev/video0` reabriu ([run-24](evidence/linux/kde_wayland_pipewire/2026-12-06/run-24.json)). Retry após falha injetada e retry limitado de PipeWire passaram. O pedido de acesso pelo Camera Portal agora tem cancelamento explícito e por `Drop`, com fechamento limitado do objeto Request ([run-49](evidence/linux/kde_wayland_pipewire/2026-12-06/run-49.json)). O worker V4L2 multi-planar está implementado, mas requer uma câmera desse tipo para validação; unplug físico e grant Camera Portal seguem pendentes.
| Vídeo | `VID-001=P`; `VID-002=P`; `VID-003=P`; `VID-004=P`; `VID-006=P` | O importador DMA-BUF linear como storage `VkBuffer` processou frames reais na Intel Iris Xe sem CPU source read, row-pack ou upload. O readback ainda alimenta OpenH264 software ([run-12](evidence/linux/kde_wayland_pipewire/2026-12-06/run-12.json), [run-18](evidence/linux/kde_wayland_pipewire/2026-12-06/run-18.json)). Compute Vulkan também passou na MX450 com entrada sintética ([run-21](evidence/linux/kde_wayland_pipewire/2026-12-06/run-21.json)). A rechecagem atual confirmou que o driver NVIDIA 620.73.04 cria device Vulkan; a MX450 ainda recusa NVENC, as GPUs não anunciam Vulkan Video H.264 e Intel VA-API não anuncia perfil H.264 de encode ([run-28](evidence/linux/kde_wayland_pipewire/2026-12-06/run-28.json)). OpenH264 permanece como fallback comprovado. Fences assíncronas, Portal DMA-BUF e saída GPU-residente seguem abertos.
| Compartilhamento | `SHR-001=P`; `SHR-002=P`; `SHR-003=P`; `SHR-004=P`; `SHR-005=P`; `SHR-006=T` | Portal capturou monitor e janela; pausa/retomada preservou consentimento ([run-01](evidence/linux/kde_wayland_pipewire/2026-12-06/run-01.json)). Tela Firefox + sink padrão passou soak de 15 min ([run-61](evidence/linux/kde_wayland_pipewire/2026-12-05/run-61.json)). As tentativas run-26/run-27/run-28/run-29 expiraram sem seleção; run-29 confirma o cartão “YouTube — Mozilla Firefox” visível, mas sem retorno da escolha, frames ou áudio. A captura integrada solicitada por 15 min também expirou duas vezes sem confirmação do Portal; run-31 registra zero streams e nenhum soak iniciado. O adapter agora observa `Session.Closed` e encerra captura sem solicitar consentimento novamente; testes sintéticos e de inscrição Portal passaram, mas revogação emitida pelo compositor durante captura e encerramento real da origem continuam sem validação ([run-28](evidence/linux/kde_wayland_pipewire/2026-12-06/run-28.json)). Hotplug externo não foi exercitado porque não há monitor externo disponível neste host.
| RTC | `RTC-001..004=T` | Sem transporte, peer ou integração Teams.
| Qualidade | `QA-001=P`; `QA-002=P`; `QA-003=V`; `QA-004=T`; `QA-005=P`; `QA-006=P`; `QA-007=P` | Run-49 passou a suíte locked/all-targets em 107 alvos: 257 aprovados, 0 falhas e 28 ignorados; fmt, Clippy estrito e build Release também passaram ([run-49](evidence/linux/kde_wayland_pipewire/2026-12-06/run-49.json)). Os testes de adapter ficam em `tests/`, sem módulos de teste no código de produção. Soaks físicos de preview, mic, sink e tela+áudio passaram; run-48 confirmou o seletor visível com “YouTube — Mozilla Firefox”, mas a seleção não foi confirmada em 120 s, então não houve frames ou blocos de áudio ([run-48](evidence/linux/kde_wayland_pipewire/2026-12-06/run-48.json)). Runner GitHub hospedado, baseline com limites aprovados, grant/revogação real e perda física da origem permanecem pendentes.

### Gates sequenciais de zero-copy — KDE + Wayland + PipeWire

Atualização local de 06/12 ([run-42](evidence/linux/kde_wayland_pipewire/2026-12-06/run-42.json), [run-43](evidence/linux/kde_wayland_pipewire/2026-12-06/run-43.json), [run-44](evidence/linux/kde_wayland_pipewire/2026-12-06/run-44.json), [run-45](evidence/linux/kde_wayland_pipewire/2026-12-06/run-45.json), [run-46](evidence/linux/kde_wayland_pipewire/2026-12-06/run-46.json), [run-47](evidence/linux/kde_wayland_pipewire/2026-12-06/run-47.json), [run-48](evidence/linux/kde_wayland_pipewire/2026-12-06/run-48.json), [run-49](evidence/linux/kde_wayland_pipewire/2026-12-06/run-49.json)): o driver NVIDIA está carregado e Vulkan compute funciona; sessões NVENC, VA-API H.264 e Vulkan Video falharam neste host. O cleanup ScreenCast passou em seis testes e numa sessão KDE real curta; o pedido Camera Portal agora é cancelável e fecha o objeto Request em timeout/cancelamento. A suíte workspace passou com 257 aprovados, 0 falhas e 28 ignorados em 107 alvos, além de fmt, Clippy estrito e build Release. Na run-48, o seletor abriu e mostrou “YouTube — Mozilla Firefox”, mas não recebeu confirmação em 120 s; nenhum frame ou bloco de áudio foi capturado. A sonda anterior do run-47 não mostrou stream de áudio ativo. O soak run-61 continua sendo a evidência A/V combinada aprovada. O perfil segue parcial e o runner hospedado ainda não foi executado.

Reprobe atual [run-36](evidence/linux/kde_wayland_pipewire/2026-12-06/run-36.json): driver NVIDIA 620.73.04 ativo e Vulkan compute inicializado na MX450 e Iris Xe. Vulkan Video H.264 não está anunciado; a tentativa NVENC falha `unsupported device`, Intel VA-API não anuncia perfil H.264. OpenH264 segue sendo o fallback usado pelo roundtrip.

Atualização de recovery [run-38](evidence/linux/kde_wayland_pipewire/2026-12-06/run-38.json): após uma desconexão em stream ativo, V4L2 tenta reabrir até 15 vezes o mesmo device estável com backoff limitado a 25,75 s e permite cancelar durante as esperas. Os contratos passaram; a remoção/reconexão física continua sem ensaio neste host.

Estes gates refinam a aceitação dos itens `AUD-*`, `CAM-*`, `VID-*`, `SHR-*` e `QA-*` para a prioridade atual. São estados adicionais de cópia/ownership; não promovem os estados funcionais existentes. Consultar a [auditoria de buffers](NATIVE_RENDERING.md#correção-de-rota-linux-kde--wayland--pipewire) para a inspeção do código e o ownership exigido.

| Ordem | Rota existente | Estado atual | Condição sequencial de saída |
|---:|---|---|---|
| 1 | Contrato de áudio nativo no core | `V` | `AudioBlock` representa storage nativo e preserva APIs de amostra/metadata/fila sem impor tipo PipeWire ao core; testes comuns cobrem validação e release de lease. |
| 2 | Lease/retorno de buffers PipeWire no adapter Linux | `P` | Captura retém buffers por lease e devolve no worker após drop; stop com bloco externo vivo e restart do PipeWire passaram. Falha/revogação mantendo lease e soak ainda precisam ser provados. |
| 3 | PipeWire microphone e monitor | `P` | Stream de microfone entregou blocos F32LE (a fonte da VM está silenciosa); loopback de tom foi recebido no monitor. Falta prova acústica inteligível de microfone e soak sob pressão. |
| 4 | V4L2 camera | `P` | A webcam integrada entregou frames físicos por MMAP e DMA-BUF; o caminho `VkBuffer` passou por Vulkan compute na Intel. Single-planar e multi-planar têm workers no adapter; falta validar multi-planar com hardware. Fences de liberação e perda física/reconexão seguem sem exercício neste host. |
| 5 | PipeWire camera Video/Source | `P` | A source física entregou frames DMA-BUF e completou roundtrip Vulkan→NV12→OpenH264→decode em 2/2 frames ([run-18](evidence/linux/kde_wayland_pipewire/2026-12-06/run-18.json)); readback para o encoder software ainda é necessário. |
| 6 | Portal ScreenCast | `P` | Seletor real consentido entregou frame legível depois do retorno, com zero cópias CPU e leases. O adapter observa `Session.Closed` e termina a captura sem reconsentir; o sinal real de revogação durante uma captura com lease ainda precisa ser exercitado. |
| 7 | PipeWire playback | `P` | Buffer lease e tom gerado passaram loopback com `staging_copy_bytes=0` e `output_copy_bytes=0`; API que recebe slice caller-owned contabiliza uma cópia de entrada. |
| 8 | DMA-BUF → Vulkan/EGL | `P` | DMA-BUF linear single-plane foi importado como storage `VkBuffer` e processado por Vulkan compute na Intel Iris Xe, inclusive com frames reais V4L2 e PipeWire; entrada sem CPU read, row-pack ou upload. `VkImage` para YUYV/modifier 0 falha, e readback alimenta OpenH264 software. Fences assíncronas, modifiers adicionais e saída GPU-residente seguem pendentes ([run-12](evidence/linux/kde_wayland_pipewire/2026-12-06/run-12.json), [run-18](evidence/linux/kde_wayland_pipewire/2026-12-06/run-18.json)). |
| 9 | Matriz de cópias e estabilidade | `P` | Áudio, playback, V4L2 físico, PipeWire Video/Source e Portal físico provaram leases/cópias explícitas dentro dos caminhos exercitados; o caminho câmera→compute não lê nem envia a origem pela CPU. Soak/recovery sob perda física, fences de liberação, DMA-BUF do Portal de tela e readback para codec software permanecem abertos. |

Não marcar um gate posterior como concluído enquanto o anterior estiver incompleto. Compilação, fixtures de contrato, tipo `DmaBuf` observado e handle mantido sem consumo não satisfazem os gates de execução.

### Linux GNOME + PulseAudio (`GNOME PA`)

Nenhum runtime GNOME+PulseAudio real está registrado. Não aplicar resultados KDE nem classificar `pipewire-pulse` como PulseAudio nativo.

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001..005=I` | Core e probes Linux existem; sem execução em sessão GNOME+PulseAudio. |
| Detecção Linux | `LIN-001..007=I`; `LIN-008=P` | Testes fixtures/modelos e código de probes existem; GNOME/Mutter, daemon Pulse real, Portal/backend e seleção automática composta não foram validados juntos. |
| Áudio | `AUD-001..008=T` | Não há adapter de streams PulseAudio; captura/reprodução/loopback e AEC pendentes. |
| Câmera | `CAM-001..003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=T` | V4L2 e contracts de frames existem, mas nenhum device/session deste perfil foi testado. |
| Vídeo | `VID-001=I`; `VID-002..007=T` | Código de fila/captura CPU existe sem caminho GPU/codec/remoto/compositor neste perfil. |
| Compartilhamento | `SHR-001..004=I`; `SHR-005..006=T` | Código Portal existe, mas nenhum Portal GNOME/session/stream deste perfil foi iniciado; sem Pulse loopback ligado ao share ou RTC. |
| RTC | `RTC-001..004=T` | Sem transporte/peer/Teams. |
| Qualidade | `QA-001=V`; `QA-002=I`; `QA-003=I`; `QA-004=T`; `QA-005=I`; `QA-006=I`; `QA-007=T` | Contratos comuns passaram em Linux, não em host GNOME PA; suite de perfil, runtime, E2E, baseline e CI estão pendentes. Criar e executar `tests/linux/gnome_pulseaudio/`. |

### Linux GNOME + PipeWire (`GNOME PW`)

Nenhum runtime GNOME+PipeWire está registrado. O adapter PipeWire e os casos exercitados no KDE são implementação compartilhável, não prova de GNOME Shell/Mutter, backend Portal GNOME, WirePlumber ou comportamento real deste perfil.

| Área | Estado por ID | Evidência / pendência neste perfil |
|---|---|---|
| Foundation | `FND-001..005=I` | Core e adapters existem; desktop/sessão, permissions e devices deste perfil não foram executados. |
| Detecção Linux | `LIN-001..007=I`; `LIN-008=P` | Código de detecção e PipeWire/Portal existe e tem fixtures/KDE tests; GNOME/Mutter/portal backend e seleção completa não foram testados neste runtime. |
| Áudio | `AUD-001..003=I`; `AUD-004=P`; `AUD-005..008=T` | Adapter PipeWire para captura, playback e monitor existe; todos os resultados disponíveis são KDE/PW. Mixagem, AEC, codec e clock/latência integrada pendentes. |
| Câmera | `CAM-001..003=I`; `CAM-004=T`; `CAM-005=I`; `CAM-006=T` | Source PipeWire e V4L2 existem mas não foram executados em GNOME; sem preview/GPU/encoder neste perfil. |
| Vídeo | `VID-001=I`; `VID-002..007=T` | Frames e filas CPU do adapter são reaproveitáveis; nenhuma validação de GPU, encoder, decoder, peer, compositor ou adaptação. |
| Compartilhamento | `SHR-001..005=I`; `SHR-006=T` | Portal/PipeWire monitor e captura de sistema estão codificados, mas nenhum stream GNOME real foi provado; áudio não associado nem transmitido. |
| RTC | `RTC-001..004=T` | Sem transport/peer/Teams. |
| Qualidade | `QA-001=V`; `QA-002=I`; `QA-003=I`; `QA-004=T`; `QA-005=I`; `QA-006=I`; `QA-007=T` | Contratos comuns executaram em Linux sob outro runtime; criar suite independente, executar GNOME+PipeWire real, E2E, baseline e CI. Criar `tests/linux/gnome_pipewire/`. |

## Detecção automática de ambiente Linux — checklist comum dos quatro perfis

A detecção não pode depender somente de `XDG_CURRENT_DESKTOP`, `XDG_SESSION_TYPE`, presença de pacote ou nome de executável. O adapter deve confrontar hints com conexão/protocolo Wayland/X11, owners D-Bus, identidade do servidor de áudio, PipeWire registry, Portal configurado/ativo, devices e GPU. Desktop, sessão gráfica, áudio, captura Portal, câmera e GPU são eixos separados; caso híbrido ou evidência contraditória permanece `Unknown`/ambígua e deve explicar por quê, sem selecionar silenciosamente o caminho mais conveniente.

| Gate | Estado da implementação/teste | Estado de execução |
|---|---|---|
| Distinguir Wayland, X11, XWayland/misto, headless, desconhecido e hints contraditórios por evidência de conexão/protocolo. | **Implementado/testado com fixtures:** `media-platform/src/linux_model.rs`, probes em `media-platform/src/linux.rs`, `tests/linux/runtime_detection.rs` e `x11_extensions.rs`. | KDE Fedora real confirmou Wayland + XWayland; X11 puro, outros desktops e headless live não foram auditados por perfil. |
| Identificar KDE/KWin, GNOME/Mutter, wlroots e compositor desconhecido por protocolos/owners D-Bus; ausência/timeout é resultado próprio. | **Implementado parcialmente/testado com fixtures:** `tests/linux/compositor_detection.rs`, `desktop_hints.rs`; a evidência live é KDE. | GNOME/Mutter e wlroots reais não auditados. |
| Distinguir PulseAudio nativo de `pipewire-pulse`, PipeWire nativo, ALSA e JACK sem iniciar services; detectar input/output existentes. | **Implementado parcialmente/testado:** classificação Pulse e prioridade de backend têm fixtures em `tests/linux/audio_backend_detection.rs`; PipeWire, ALSA e JACK são sondados. Não há adapter de áudio Pulse stream. | PipeWire nativo foi observado em KDE/PW; PulseAudio nativo e compatibilidade `pipewire-pulse` por perfil não foram validados em host real. |
| Detectar Portal service/interface/versão, backend selecionado, cancelamento, FD e negociação de stream. | **Implementado/testado** em modelos e Portal KDE; falhas/versões cobertas por contrato. | KDE Portal v6 capturou frames na VM; GNOME portal backend, Pulse profiles, X11 puro, consentimento repetido/revogado continuam pendentes. |
| Descobrir PipeWire server/core/registry/nodes e MemPtr/MemFd/DmaBuf/MemId; detectar restart/removal e diferenciar captura ativa de capacidade anunciada. | **Implementado/testado parcialmente**; `tests/linux/kde_wayland_pipewire/` cobre memória/streams/recovery. | Runtime de áudio/tela/câmeras e recovery de serviços foi provado em KDE/PW; DMA-BUF da câmera importado na Intel Iris Xe e processado por Vulkan, com readback para o encoder. DMA-BUF direto de tela Portal, recovery após perda física da origem e outros perfis pendentes. |
| Inventariar V4L2, formatos, acesso, single/multi-planar e erro de device; inventariar Vulkan vendor/API/extensões/driver sem alegar importação real. | **Implementado parcialmente/testado** com fixtures `v4l2_capture.rs`, `gpu_vendor_detection.rs`, `vulkan_extensions.rs`. | UVC integrada passou por V4L2 single-planar MMAP e PipeWire Video/Source; o adapter agora implementa multi-planar MMAP e contratos de layout/payload, sem câmera desse tipo disponível para ensaio. DMA-BUF foi importado como storage buffer na Intel Iris Xe e alimentou Vulkan compute. Validação física de importação multi-plano, modifiers não lineares e hotplug externo segue pendente. |
| Selecionar automaticamente `KDE PA`, `KDE PW`, `GNOME PA` ou `GNOME PW` a partir das evidências independentes; classificar ambientes híbridos/ambíguos e explicar seleção/fallback. | **Pendente como seletor completo.** `select_linux_audio_backend` seleciona rota de áudio a partir de booleans/identidade; não fecha o perfil composto nem os adapters. | Só KDE/PW tem perfil real registrado; os outros três perfis não foram auditados em runtime. |
| Executar os mesmos casos de contrato/integração, isolados por profile e por sessão Wayland/X11 aplicável. | **Pendente como matriz completa.** Há cenários comuns e uma árvore de testes KDE/Wayland/PipeWire; três árvores de perfil faltam. | Não declarar Linux multiplataforma completo com base numa VM KDE/PW. |

### Identificação e seleção Linux ainda requerem estes casos

- [ ] `LIN-001/002`: probes recusados, timeout, sessão sem compositor, XWayland com DISPLAY presente, hints falsos/ausentes e compositor desconhecido.
- [ ] `LIN-003`: PulseAudio nativo identificado por server identity; `pipewire-pulse` classificado como PipeWire+compatibilidade; PipeWire nativo e grafo ativo diferenciados; ALSA/JACK disponíveis/ausentes sem iniciar daemons.
- [ ] `LIN-004`: Portal ausente, interface antiga, vários backends, `portals.conf`, owner escolhido/recusado, cancelamento/negação, FD inválido e revogação.
- [ ] `LIN-005`: PipeWire connection refused/timeout, registry vazio, node removido, formatos incompatíveis, cada memory type, server restart e tentativa limitada sem reusar FD obsoleto.
- [ ] `LIN-006/007`: `/dev` inacessível vs sem câmera; ensaio físico V4L2 multi-planar e hotplug; Vulkan extension anunciada mas import/fence/modifier incompatível; Intel/AMD/NVIDIA/software/ausente. O worker multi-planar tem contratos, mas precisa de câmera compatível para provar o stream. O caso de concorrência V4L2 passou com `DeviceBusy`/EBUSY e reabertura após cleanup ([run-24](evidence/linux/kde_wayland_pipewire/2026-12-06/run-24.json)).
- [ ] `LIN-008`: combinar os eixos e selecionar o perfil sem input manual; testar perfis KDE/GNOME × PA/PW, ambos modos de sessão quando suportados e resultados ambíguos.
- [ ] Cada relatório registra fatos, fonte de cada probe, resultado/erro, prioridade escolhida e capacidade que falta; nenhum booleano `linux_available` esconde diferenças.

## Estratégia de testes e organização

Todos os testes continuam externos ao código de produção e registrados explicitamente em `native-media-engine/tests/Cargo.toml`, conforme `native-media-engine/AGENTS.md`. Não mover nem alterar testes nesta tarefa documental.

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
  interoperability/               # futuro RTC/Teams, conforme autorização/decisão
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
| End-to-end | Fluxo de peer/chamada e produto, com áudio/vídeo/share nos dois sentidos e reconexão. | Somente após RTC/app; fixture sintética e loopback local não substituem peer real. |
| Regressão | Casos fixos que reproduzem defeitos de lifecycle/permission/format, executados após a correção. | Reproduzir no mesmo OS/profile e preservar erro original. |
| Soak/estabilidade | Sessão longa, bounded memory/handles/queues, stop/reopen, troca de device e restart. | Definir duração/carga de forma reproduzível; não extrapolar do soak de uma única câmera para chamadas. |
| Benchmark | Latência, CPU/GPU/RAM, drops/jitter e energia quando disponível. | Repetições/configuração equivalente; baseline primeiro, metas aprovadas depois. |

### Cobertura atual encontrada

- **Common:** contracts de capability, áudio, codec, lifecycle, seleção/transferência, frame e fila em `tests/common/`; contracts executados nos workspaces Mac, Fedora Linux e Windows ARM64 conforme `TEST_MATRIX.md`.
- **macOS:** inventários; captura/switch/formato/FPS e pressão de fila de câmera; mic/playback/loopback; ScreenCaptureKit picker/display/window; clocks; Metal NV12/P010/YUYV/HDR/composição; VideoToolbox encoder/decoder; preview soak. Testes físicos/permissão permanecem opt-in. Os gates físicos não concluídos estão listados em `CAM-005`, `SHR-004..005`, `AUD-008`, `QA-005..006`; o CAM-003 passou no Mac com testes físicos dedicados e evidências separadas.
- **Linux:** fixtures de runtime/compositor/audio/Portal/V4L2/Vulkan e integração no perfil KDE Wayland+PipeWire. A suíte Fedora documentada passou com 168 aprovados e 10 ignorados; os três outros perfis Linux não têm diretórios/teste de runtime próprio ainda. A cobertura de 4 perfis não está concluída.
- **Windows:** Media Foundation inventory, contrato de frame da câmera, roundtrip de software H.264 e WGC support/contracts; captura física de câmera e WGC ficam ignoradas. WASAPI não existe no adapter atual.
- **RTC/E2E:** não há tests em `tests/interoperability/` nem envio/recebimento de peer ou reunião real. Não marcar `QA-004` com teste de captura local, codec sintético ou lab.
- **CI:** nenhum workflow de plataforma está registrado em `TEST_MATRIX.md`; `QA-007` permanece pendente.

## Critérios de conclusão do MVP integrado multiplataforma

Esta é a meta final do produto integrado, não o gate do marco standalone macOS resumido no início. Ela requer comunicação audiovisual bidirecional funcionando nos seis ambientes, não somente a engine compilar ou um preview local abrir. Só declarar o MVP integrado concluído depois de todos os itens obrigatórios abaixo estarem `V` nos alvos aplicáveis e dos limites aceitos estarem aprovados pelo produto:

1. Foundation detecta dispositivo/permissão/runtime e seleciona a rota certa sem iniciar streams passivos nem usar fallback silencioso (`FND-*`, `LIN-*`).
2. Áudio de mic e playout simultâneos operam com clocks e formatos claros; AEC/feedback satisfatórios e recovery são validados (`AUD-001..008`).
3. Camera/video local e remoto executam captura→encode→transport→decode→render; hardware é confirmado quando escolhido e fallback é reportado (`CAM-*`, `VID-*`).
4. Monitor/janela/áudio do sistema têm consentimento, captura, transmissão, sincronização, pause/stop/recovery (`SHR-*`).
5. Chamada 1:1 e grupo têm tracks de participantes, controls, device switching, sharing durante chamada e cleanup/rejoin (`RTC-*`, `CALL-*`, `APP-001`).
6. Testes comuns, integração física por SO/perfil, os quatro perfis Linux independentes e E2E estão completos (`QA-001..005`, `QA-007`).
7. Baselines por profile medem os valores necessários e uma decisão documentada aprova metas numéricas de latência, perda, recursos, estabilidade e escalabilidade (`QA-006`).
8. `stop`/leave/reconnect liberam devices, streams, filas, handles, fences, pools e surfaces; sessão nova funciona após encerramento (`FND-004`, `CALL-004`).

A engine standalone pode avançar sem a interop Teams terminada, mas não pode ser chamada “MVP integrado” até `RTC-004`, `APP-001` e `QA-004` passarem nos fluxos reais. Hardening não precisa esperar que todo hardware especializado existente no mercado seja testado; precisa cobrir os alvos/dispositivos definidos, fallback e compatibilidade acordados e registrar exceções sem alegar paridade não comprovada.

## Pós-MVP e otimizações preservadas

Essas capacidades permanecem no backlog; sua presença no backlog não apaga implementações exploratórias já feitas nem tira os requisitos P0 de baixo consumo e GPU-first.

| ID/área | Estado conhecido | Trabalho pós-MVP |
|---|---|---|
| `VID-002`, composição Metal | Mac já importa/processa NV12, P010 e YUYV; composição sintética e algumas fontes físicas passaram. | Zero-copy universal, fences explícitas e mais fontes independentes; comprovar transferência por fronteira. |
| `LIN-005/007`, DMA-BUF | PipeWire classifica MemPtr/MemFd/DmaBuf/MemId; DMA-BUF linear de câmera foi importado como storage `VkBuffer` e processado na Intel Iris Xe. `VkImage` YUYV/modifier 0 falha; o readback de saída alimenta o encoder software. | Ampliar formatos/modifiers e fences assíncronas; provar composição/encode com superfície GPU-residente e a rota DMA-BUF da tela Portal; manter fallback CPU medido. |
| `VID-002`, cor/HDR | Captura física do XDR interno via ScreenCaptureKit passou em P3/PQ nos presets local e canônico; P010 PQ/HLG em BT.2020 e Display P3 passou pela seleção de attachments e tone mapping Metal→sRGB em fixtures. | Exercitar playback de conteúdo HDR conhecido e medir/inspecionar apresentação EDR visual; os presets ScreenCaptureKit testados emitem P3/PQ, enquanto HLG físico permanece sem source nesta máquina. |
| `VID-006`, efeitos | Compositor Mac aceita até nove tiles de formato conhecido. | Layouts/overlays/efeitos opcionais, uso energético e composição de fontes independentes; não confundir com tracks remotas. |
| `VID-007`, adaptação | Política de seleção local existe; adaptação de rede ainda ausente. | Ajuste de resolução/FPS/bitrate, keyframe/congestion feedback e renegociação depois do RTC funcional. |
| Codec/hardware | H.264/HEVC Mac e H.264 MFT software no Windows têm evidência. | Expandir codecs/profiles e validar perfis de driver/GPU além do mínimo MVP, com fallback observável. |
| Diagnóstico/benchmark | Mac tem medições exploratórias e Linux tem métricas de stream. | Profiles adicionais, energia/Instruments, thresholds de regressão e automação depois de fixar baselines. |

## Achados da auditoria e reclassificações

A leitura estática dos crates, manifests, adapters, testes e documentos encontrou:

- `media-core` possui contratos neutros para frames, capabilities, métricas, codec de vídeo, lifecycle e queues; `media-platform` mantém adapters condicionados por OS; `media-engine-lab` é o harness. A separação de OS já existe, mas isso não significa que exista integração RTC/orquestração de chamada.
- **macOS tem a fatia local mais avançada:** AVFoundation, CoreAudio capture/playback/process tap, ScreenCaptureKit/picker, Metal import/process/compositor, VideoToolbox e preview de diagnóstico. Testes/evidências incluem formatos/FPS, 15 min preview, captura física XDR→P3/PQ, fixtures HDR PQ/HLG e encode/decode acelerado local. Permanecem os limites listados no ledger e em `KNOWN_LIMITATIONS.md`.
- **Linux tem probes e streams PipeWire/V4L2**, Portal ScreenCast e capture/playback PipeWire, porém só KDE/Wayland+PipeWire possui validação de runtime nesta VM; V4L2/PipeWire Video e Portal retêm buffers nativos; a câmera negocia DMA-BUF, e storage `VkBuffer` linear foi importado na Intel Iris Xe para Vulkan compute sem CPU read/row-pack/upload. A source PipeWire real completou dois frames no roundtrip H.264. O Portal de tela negociou MemFd, e sua importação DMA-BUF direta segue sem prova. O `libpulse-binding` é usado para probe, não prova implementação de captura/playback PulseAudio.
- **Windows tem mais que inventário:** Source Reader assíncrono e retenção IMFSample, sessões MFT H.264/HEVC e adapter Windows Graphics Capture com surfaces D3D11 estão implementados. O roundtrip ativo validado foi H.264 software com frames sintéticos; nenhum frame físico de câmera/tela nem aceleração MFT foi comprovado.
Reclassificações aplicadas nesta normalização:

1. Antigos `[x]` de detecção/Portal sob “KDE + PulseAudio” foram reclassificados para **implementado ou fixture, execução KDE+PA pendente**. O registro live era Fedora KDE/Wayland + PipeWire, não PulseAudio nativo.
2. O checklist KDE+PipeWire permanece o único com evidência de Portal/câmera/áudio em runtime; quando houve apenas `llvmpipe`, CPU-accessible buffers sem GPU import ou captura isolada, isso não foi promovido a GPU accelerated, importação GPU, mic inteligível ou screen-share enviado.
3. Mac local capture/preview/codec que estava `[x]` continua concluído para a fatia local, mas a matriz de feature maior usa `P`/`T` se faltar envio remoto, call composition, permissões completas ou source física HDR.
4. Windows MF/WGC não é tratado como completamente pendente: a implementação e os testes sintéticos/probes são preservados como `I`/`P`; hardware runtime e captura real continuam sem validação.
5. HLG/PQ sintético continua distinto da captura HDR física: ScreenCaptureKit→Metal passou com P3/PQ nos dois presets do XDR; HLG físico, playback de conteúdo HDR conhecido e avaliação visual EDR continuam sem execução.

## Rastreabilidade do checklist anterior

Os nomes de seção são mantidos como trilha de origem para que nenhum tópico antigo desapareça. Resultados numéricos, datas, comandos e JSONs não precisam ser duplicados aqui: continuam nas fontes indicadas e vinculam aos mesmos IDs.

| Seção anterior | Novos IDs / seção destino | Fonte histórica preservada |
|---|---|---|
| macOS — descoberta, sessão, permissões | `FND-001..005`; ledger MAC | `TEST_MATRIX.md` — capability discovery e estado TCC. |
| macOS — câmera, importação, preview; modos/FPS; switch, fila e cleanup | `CAM-001..006`, `VID-001..002`, `VID-006`; ledger MAC | `tests/macos/`, `evidence/macos/camera-modes-fps-recovery/`, `preview-window-lifecycle/`, `camera-yuyv-benchmark/`, `camera-yuyv-continuous-composition-benchmark/`. |
| macOS — captura de display, janela e picker | `SHR-001..004`; ledger MAC | `tests/macos/screen_*`, `screen_content_picker*`, `evidence/macos/screen-picker-*/`. |
| macOS — microfone, playback, system audio e clocks | `AUD-001..008`, `SHR-005`; ledger MAC | `tests/macos/audio_*`, `system_audio_capture.rs`, `media_clock_synchronization.rs`, evidências correspondentes. |
| macOS — GPU, composição, VideoToolbox e HDR | `CAM-006`, `VID-001..004`, `VID-006`, `QA-006`; ledger MAC | `tests/macos/*metal*`, `p010_*`, `color_metadata.rs`, `video_toolbox_*`, `NATIVE_RENDERING.md`, `PERFORMANCE_BASELINE.md`. |
| macOS — qualidade, integração futura e pendências físicas | `FND-004`, `RTC-*`, `APP-001`, `CALL-*`, `QA-*` | `MIGRATION_ROADMAP.md`, `KNOWN_LIMITATIONS.md`, `TEST_MATRIX.md`; nenhum gate app/Teams foi apagado. |
| Linux KDE + PulseAudio | `FND-*`, `LIN-*`, `AUD-*`, `CAM-*`, `VID-*`, `SHR-*`, `QA-*` do ledger KDE PA | Fixtures `tests/linux/` e evidência KDE/PW preservadas, sem apropriar runtime para Pulse. |
| Linux KDE + PipeWire | mesmos IDs, ledger KDE PW | `tests/linux/kde_wayland_pipewire/`, execução Fedora 45 em `TEST_MATRIX.md` e evidências/saídas registradas. |
| Linux GNOME + PulseAudio | mesmos IDs, ledger GNOME PA | Requisitos anteriores preservados; runtime ainda sem evidência. |
| Linux GNOME + PipeWire | mesmos IDs, ledger GNOME PW | Requisitos anteriores preservados; implementação compartilhada não conta como runtime GNOME. |
| Windows APIs, adapters e testes | `FND-*`, `CAM-*`, `VID-*`, `SHR-*`, `QA-*` do ledger WIN | `tests/windows/`, `PLATFORM_CAPABILITIES.md`, `README.md` e `TEST_MATRIX.md`. |
| Contratos comuns, conclusão standalone e CI | catálogo `QA-001..007`; MVP gates | `tests/common/`, `MIGRATION_ROADMAP.md`, cobertura registrada e estado CI em `TEST_MATRIX.md`. |

## Atualização futura do checklist

1. Antes de editar estado, verificar o código e a entrada de teste no manifest, não confiar no texto anterior deste arquivo.
2. Implementar só a fatia autorizada no adapter dono; conservar contratos neutros e isolation rule de `native-media-engine/AGENTS.md`.
3. Atualizar primeiro o ID atômico no ledger do OS/perfil que executou; uma execução Linux atualiza apenas o perfil observado.
4. Registrar comando, OS/distro/versão, arquitetura, sessão, compositor, servidor de áudio, Portal, device/GPU/driver e nível de evidência em `TEST_MATRIX.md`/JSON.
5. Recalcular a matriz resumida deste documento a partir dos ledgers; atualizar `KNOWN_LIMITATIONS.md` e `MIGRATION_ROADMAP.md` somente quando a realidade/gate mudar.
6. Não marcar `V` com build, mock, inventário, API anunciada ou fixture quando o aceite requer stream/hardware. Preservar test skip e bloqueador real como estado explícito.
7. Medição exploratória é evidência de execução, não meta de performance; primeiro fixar baseline, depois aprovar e versionar target.

## Bloqueadores reais do MVP no estado auditado

### Estado específico do objetivo zero-copy/GPU-first

- **macOS — parcial para o objetivo estrito:** AVFoundation NV12→VideoToolbox H.264 passou sem compute nem conversão: seis superfícies IOSurface nativas produziram seis pacotes no encoder de hardware; a reexecução com a C920 está em [`run-06`](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-06.json), com resultado anterior em [`run-04`](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-04.json). A rota que exige transformação passou com a C920 externa: Metal escreveu seis frames no pool IOSurface da própria sessão VideoToolbox, sem readback CPU ([`run-05`](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-05.json); execução anterior em [`run-03`](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-03.json)). Import Metal de câmera e ScreenCaptureKit e encode/decode H.264/HEVC permanecem cobertos pelas provas anteriores ([`run-01`](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-01.json)). O adapter não expõe flatten de packet nem readback para Vec: diagnósticos Metal usam MTLBuffer compartilhado e reportam zero bytes copiados. Transferências internas de frameworks/drivers ainda não foram provadas; conversão/composição escreve uma nova surface final porque transforma pixels.
- **Linux — gate zero-copy/GPU aberto:** V4L2 single-planar e multi-planar, PipeWire video e Portal retêm buffers/planos nativos; Portal e V4L2 passaram testes físicos sem cópia explícita pelo adapter. V4L2/PipeWire DMA-BUF linear single-plane foi importado como storage `VkBuffer` na Intel Iris Xe, com sync-file de aquisição, device matching e processamento compute validados; houve zero CPU source read/row-pack/upload e readback NV12 para OpenH264 software. Não é zero-copy até o codec. O worker V4L2 multi-planar está implementado e o importer aceita descritores por plano NV12/P010; falta validar ambos fisicamente neste host. Fence de liberação assíncrona, modifiers não lineares, output GPU-residente e Portal DMA-BUF permanecem pendentes; Portal de tela negociou MemFd. Contadores `cpu_mapped_frames/bytes` indicam acesso aos mesmos buffers via mapeamento CPU, não cópia de payload. Ver o mapa em `NATIVE_RENDERING.md`.
- **Windows — parcial, sem prova ponta a ponta:** captura MF pode reter `IMFSample` com D3D11 e o encoder MFT aceita esse sample nativo após validar LUID; WGC retém `ID3D11Texture2D`. Porém saída encode→packet e packet→decoder fazem cópias via `copy_sample_buffers`/buffer MF, e ainda faltam integração GPU/RTC, profiling e teste físico câmera→encoder HW. Ver o mapa estático em `NATIVE_RENDERING.md`.
- **Meta global — aberta:** “100% zero-copy” permanece não comprovada até fechar os três adapters e separar alias/import, transform GPU, cópia CPU, readback e transferências internas de cada framework/driver.

- O fluxo de transporte RTC, codec de áudio, negociação, envio/recepção de vídeo, signaling Teams e integração ao app ainda precisam ser decididos/implementados; sem isso não existe chamada bidirecional ou E2E.
- Adapter WASAPI e os streams PulseAudio nativos não existem. Os quatro perfis Linux ainda não são descobertos/validados como uma matriz: apenas KDE+PipeWire tem runtime registrado.
- A evidência Linux x86_64 atual importa DMA-BUF de câmera como storage `VkBuffer` na Intel Iris Xe e completa compute Vulkan com entrada sem cópia CPU; o readback para OpenH264 software continua. Esta evidência é distinta da VM Fedora arm64 histórica com `llvmpipe`. A MX450 executa Vulkan compute, mas NVENC retorna `unsupported device`, a VA-API Intel não anuncia perfil de H.264 encode e Vulkan Video H.264 não está disponível neste host. Windows ainda não tem captura física Source Reader/WGC nem hardware MFT provado.
- O CAM-003 do Mac foi validado com C920: IOKit detectou a remoção USB durante captura, `DeviceDisconnected` encerrou o stream, o ID ausente foi recusado e, após reconectar, a captura voltou a entregar frames. A falha pós-lease também restaurou modo/FPS e reabriu a câmera com frames nativos. A execução integrada adicional que combina hotplug e lease ativa aguarda evento físico; o ramo exclusivo `DeviceBusy` não ocorreu porque AVFoundation permitiu concorrência. Hotplug físico de monitor foi validado standalone e no fluxo combinado: a remoção do display 1920×1080 gerou uma falha de stream, sem frames após a perda; após reconexão, a tela e o áudio voltaram com os demais fluxos ativos e cleanup limpo ([evidência](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-display-hotplug-run-01.json)). Captura HDR P3/PQ pelo ScreenCaptureKit no XDR interno passou; playback de conteúdo HDR conhecido e avaliação visual/luminosa EDR continuam sem execução.
- Não há teste E2E de chamada nem CI por OS/perfil. Existem gates numéricos iniciais aprovados somente para câmera isolada e captura/drenagem concorrente no Mac M4; o perfil concorrente com compute Metal tem baseline observado, mas ainda não gate aprovado. Não existem limites universais de produto nem baseline equivalente nos demais ambientes; esses gates continuam necessários antes de declarar o MVP multiplataforma.
