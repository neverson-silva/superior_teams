# Roadmap de features por sistema operacional

**Atualizado em:** 2026-12-02

**Foco de implementação atual:** macOS (D-019). Os estados e evidências Windows/Linux já registrados são preservados; novos incrementos específicos desses adapters ficam adiados nesta fase.

**Fonte de status por feature:** este documento

Este é o checklist vivo da engine: cada capacidade aparece sob o sistema operacional que a implementa. O [`MIGRATION_ROADMAP.md`](MIGRATION_ROADMAP.md) mantém as fases e os gates gerais; aqui fica o andamento concreto de cada feature. A decisão D-019 prioriza macOS nesta fase e usa o código do GStreamer como referência para os caminhos Apple que ele implementa. Os perfis Linux e Windows mantêm seus checklists independentes, com estado e evidências já alcançados, sem novos incrementos específicos durante este foco.

## Como atualizar o checklist

- `[x]` **Concluído:** código, testes e validação exigidos pela descrição foram feitos no sistema indicado; a evidência aparece junto ao item ou em [`TEST_MATRIX.md`](TEST_MATRIX.md).
- `[ ] **Parcial**`: parte da feature existe ou foi validada, mas resta o critério explicitado.
- `[ ] **Implementado; execução real pendente**`: código/testes existem, mas falta executar no SO, sessão, dispositivo, GPU ou driver exigido.
- `[ ] **Pendente**`: feature ainda não está implementada ou não tem a validação necessária.

Um mock, teste de política executado no Mac, cross-compilation, inventário passivo ou build não prova integração física em outro SO. Registre data, SO/versão, hardware, comando e resultado em `TEST_MATRIX.md`; depois marque aqui somente o item específico cuja evidência foi satisfeita. Preserve as alterações existentes e mantenha os testes em arquivos externos dentro de `native-media-engine/tests/{common,macos,linux,windows}/`.

## macOS — implementação e validações registradas

### Descoberta, sessão e permissões

- [x] Inventariar GPUs Metal, câmeras AVFoundation, endpoints CoreAudio e displays/janelas ScreenCaptureKit sem iniciar streams nem pedir permissão.
- [x] Ler o estado de autorização TCC de câmera e microfone sem provocar prompt; inventários continuam passivos.
- [ ] **Parcial** Validar o ciclo completo de permissão da câmera e do microfone: estado indeterminado, concessão, negação, restrição e revogação em TCC limpo.
- [ ] **Parcial** Recuperar de mudança de sessão, sleep/wake, encerramento de serviço, remoção de dispositivo e perda do device GPU.

### Câmera, importação e preview

- [x] Selecionar câmera AVFoundation por `unique_id`, receber `CVPixelBuffer` NV12 e encerrar; ID obsoleto é recusado sem selecionar outra câmera.
- [x] Inventariar passivamente dimensões, pixel format fourcc e faixas de FPS anunciadas por AVFoundation; neste Mac, a C920 reportou 33 modos e a câmera integrada 7, sem iniciar captura nem solicitar permissão.
- [x] Capturar câmera autorizada e encaminhar frames por fila limitada; testes físicos verificaram backpressure e liberação dos frames.
- [x] Importar planos NV12 com `CVMetalTextureCache` e processar frames reais em compute Metal, sem readback no caminho validado.
- [x] Manter preview AppKit + `CAMetalLayer` como prova visual opt-in; a execução registrada apresentou 271 frames reais durante 10 segundos. A engine e o novo benchmark não dependem dessa janela.
- [x] Selecionar modo AVFoundation por dimensões + FOURCC, confirmar `640×480 420v` no CVPixelBuffer entregue e restaurar o modo ativo anterior `1920×1080 420v`; teste físico opt-in em `tests/macos/camera_format_capture.rs`.
- [x] Selecionar modo AVFoundation `640×480 yuvs`, confirmar frames `PixelFormat::Yuyv`, importar como `GBGR422`, compor duas tiles por compute em BGRA8 e restaurar o modo anterior `1920×1080 420v`; teste físico opt-in em `tests/macos/camera_yuyv_capture.rs` ([evidência física](evidence/macos/camera-format-capture/2026-12-02/run-02.json)). `tests/macos/yuyv_core_video_import.rs` cobre metadados/stride/ownership, conversão limitada sintética e composição sintética de duas tiles ([evidência](evidence/macos/camera-format-capture/2026-12-02/run-03.json)).
- [x] Repetir três vezes o benchmark headless C920 `640×480 yuvs` no build release (3 s warmup, 10 s por rodada); 300 frames/rodada (~30 FPS), zero drops/rejeições/backpressure e p95 GPU de 0,086–0,093 ms. Relatórios em [`evidence/macos/camera-yuyv-benchmark/2026-12-02/`](evidence/macos/camera-yuyv-benchmark/2026-12-02/).
- [x] Repetir em release a composição física multi-tile YUYV três vezes, com 5 warmups e 100 amostras por rodada. Cada composição usou um novo par de frames AVFoundation `640×480 yuvs` em saída `640×360`; p95 GPU ficou entre 0,094 e 0,1127 ms, sem drops/rejeições, e cada rodada restaurou `1920×1080 420v`. Isso cobre composição contínua de uma fonte, não sincronização de câmeras independentes nem apresentação. Evidências em [`evidence/macos/camera-yuyv-continuous-composition-benchmark/2026-12-02/`](evidence/macos/camera-yuyv-continuous-composition-benchmark/2026-12-02/).
- [x] Compor fontes CoreVideo sintéticas NV12, P010 e YUYV simultaneamente em uma saída BGRA privada por teste headless; três tiles usaram quatro dispatches compute (incluindo clear), sem blit/readback. Teste: `native-media-engine/tests/macos/mixed_format_metal_composition.rs` ([evidência](evidence/macos/mixed-format-metal-composition/2026-12-02/run-01.json)).
- [x] Cobrir os modos e extremos de FPS anunciados pelas duas câmeras deste Mac: 28 pares modo/FPS. A câmera integrada entregou exatamente 15/30 FPS nos sete modos NV12; a Iriun aceitou os sete modos BGRA a 30/60 FPS, mas sua fonte limitou parte da cadência e redimensionou três combinações. Todas as sessões restauraram formato e FPS. Teste: `tests/macos/camera_modes_fps_and_recovery.rs` ([evidência](evidence/macos/camera-modes-fps-recovery/2026-12-02/run-02.json)).
- [x] Recusar formato e FPS não suportados antes de alterar a configuração; após cada falha, confirmar formato/FPS originais e executar capturas válidas. O teste de ID obsoleto também confirmou `DeviceIdNotFound` sem fallback para outra câmera.
- [x] Confirmar que ID obsoleto é tratado como câmera ausente (`DeviceIdNotFound`) e que não ocorre fallback silencioso para outra câmera (`tests/macos/camera_capture_lifecycle.rs`). A enumeração real com zero devices não pôde ser obtida neste Mac.
- [x] Verificar uso concorrente com preview de outra aplicação: AVFoundation reportou `in_use_by_another_application=false`, permitiu uma segunda captura e entregou frame. O ramo exclusivo `DeviceBusy` não foi acionado.
- [x] Interromper a fonte Samsung da Iriun e reconectar: enquanto o Mac exibia “No phone available”, o device AVFoundation permaneceu `connected=true`; houve 13 callbacks em 15 s e nenhum `DeviceDisconnected`. Depois da reconexão, a captura voltou a 252 frames em 10 s. Isso valida a retomada da fonte virtual, não o hotplug de um dispositivo físico ([evidência](evidence/macos/camera-modes-fps-recovery/2026-12-02/run-02.json)).
- [x] Alternar capturas entre a Iriun e a câmera integrada nos dois sentidos, confirmar identidade e stop limpo ([teste](../native-media-engine/tests/macos/camera_device_switch.rs)).
- [x] Sobrecarga controlada com fila de um frame depois de aplicar lease de modo/FPS: 11 frames substituídos, zero overflow da fila de liberação, formato/FPS restaurados e câmera reaberta com sucesso ([teste](../native-media-engine/tests/macos/camera_queue_pressure_cleanup.rs)).
- [ ] Validar hotplug físico de câmera removível e o erro `DeviceDisconnected`, encerramento do worker e nova descoberta. Iriun é uma câmera virtual e continua registrada no AVFoundation quando o Samsung pausa.
- [ ] Exercitar `DeviceBusy` com um dispositivo que AVFoundation marque realmente como exclusivo; as câmeras disponíveis permitem compartilhamento.
- [ ] Provocar uma falha de inicialização depois da lease de formato/FPS aplicada. Requisições não suportadas falham antes da lease; a recuperação após sobrecarga da fila já passou.
- [x] Exercitar resize, fullscreen, minimizar/restaurar, aspect fit, oclusão real e HiDPI na tela Retina 2×. A prova opt-in automatizada registrou 893 frames, 756 apresentações Metal concluídas e 124 frames capturados enquanto a janela estava oculta; a geometria final foi 1100×650 pixels físicos a 2× ([evidência](evidence/macos/preview-window-lifecycle/2026-12-02/run-01.json)).
- [x] Manter captura e apresentação Metal por 15 minutos na câmera integrada: 20.219 frames recebidos, 20.210 apresentações concluídas, zero rejeições e zero frames descartados pelo limite in-flight ([evidência](evidence/macos/preview-window-lifecycle/2026-12-02/run-01.json)).
- [ ] Mover a janela entre monitores com escalas diferentes e validar hotplug externo; este Mac expõe apenas um display Retina.
- [x] Ler attachments CoreVideo de primaries/matriz BT.2020 e transfer PQ/HLG em P010 sintético e comprovar que o wrapper mantém os metadados ([teste e evidência](evidence/macos/hdr-color-metadata-tone-map/2026-12-02/run-01.json)).
- [x] Implementar e validar no Metal a conversão BT.2020 P010 PQ/HLG → sRGB BGRA8, incluindo EOTF/OETF, conversão de primaries e shoulder; amostras sintéticas monotônicas atingiram 0/231/254/255 (PQ) e 0/174/239/255 (HLG). O readback é somente do teste diagnóstico; a saída realtime permanece na GPU.
- [ ] Validar propagação de metadata PQ/HLG de uma fonte física AVFoundation/ScreenCaptureKit e aparência em display HDR. Nenhuma das câmeras disponíveis anuncia P010/HDR; o teste Metal é sintético.

### Captura de display e janela

- [x] Capturar display selecionado pelo ScreenCaptureKit e processar frames NV12 via Metal; a execução física registrada recebeu 56 frames em 2 segundos.
- [x] Capturar janela selecionada por `window_id` com AppKit inicializado na thread principal; execução física recebeu frame NV12 e encerrou corretamente.
- [x] Validar o fluxo real do `SCContentSharingPicker` para janela host (NV12 560×152) e display inteiro (NV12 1512×982, display_id 1); ambos entregaram primeiro frame e encerraram a stream. [Evidência do display](evidence/macos/screen-picker-display/2026-12-02/run-01.json).
- [x] Abrir o picker em modo de seleção de aplicativo (`present_application`) e iniciar a stream a partir do aplicativo escolhido. O picker retornou filtro ScreenCaptureKit de estilo `Display` com um único aplicativo incluído; o adapter preservou o escopo como `Application`. O teste físico opt-in capturou um frame NV12 3024×1964 de `Code` (`com.microsoft.VSCode`) e encerrou corretamente ([evidência](evidence/macos/screen-picker-application/2026-12-02/run-03.json)).
- [ ] **Parcial** Validar primeiro consentimento, cancelamento, negação/revogação de Screen Recording e recuperação de stream interrompida. Captura direta exige autorização já concedida.
- [ ] **Pendente** Sincronizar/capturar áudio associado à tela quando o caso de uso exigir; hoje a captura do áudio do sistema é uma rota separada.

### Microfone, playback e áudio do sistema

- [x] Capturar ao menos um bloco F32 intercalado do microfone autorizado por HAL Audio Unit e encerrar sem erro. Teste físico passou após concessão de TCC; a execução histórica capturou 187 blocos em 2 segundos.
- [x] Submeter áudio F32 ao sink CoreAudio com fila limitada; o teste confirmou callbacks, frames consumidos, underrun silencioso e stop idempotente.
- [x] Validar retorno acústico no MacBook Pro: tom de 440 Hz enviado aos alto-falantes e detectado pelo microfone, acima do baseline de silêncio.
- [x] Capturar pelo CoreAudio process tap o tom de playback, validar amostras/timestamps e encerrar corretamente após consentimento TCC.
- [ ] **Parcial** Validar duração longa, taxas/canais alternativos, ausência/ocupação/hotplug de endpoint, negação/revogação e cleanup após falha de inicialização.
- [ ] **Pendente** Medir latência e glitches do caminho acústico e repetir em outros dispositivos; CPU, energia e latência também entram na baseline pendente.
- [x] Normalizar PTS de AVFoundation e ScreenCaptureKit para o host clock via `CMSyncConvertTime`, compatível com timestamps host do CoreAudio; teste físico câmera + microfone observou skew de 70,8 ms sem fallback de timestamp ([evidência](evidence/macos/media-clock-synchronization/2026-12-02/run-01.json)).
- [ ] **Pendente** Validar drift/jitter em sessão longa, latência ponta a ponta e sincronização contínua de playout A/V; conectar playout ao decoder e implementar/validar resampling, AEC, VAD e denoise/AGC.

### GPU, composição e codecs

- [x] Compor fontes NV12 em uma textura BGRA privada Metal limitada a 256 MiB, até nove tiles físicos, retendo CVPixelBuffers até a conclusão.
- [x] Converter NV12 e P010 sintéticos full/limited para BGRA8 por compute Metal. A conversão genérica preserva a transferência P010; a nova rota `submit_imported_p010_to_sdr_bgra_with_colorimetry` faz tone mapping BT.2020 PQ/HLG→sRGB BGRA8 no Metal e passou com attachments CoreVideo sintéticos neste M4 ([teste/evidência](evidence/macos/hdr-color-metadata-tone-map/2026-12-02/run-01.json)). Readback só é usado pelo diagnóstico; saída realtime mantém-se na GPU.
- [x] Validar dois tiles P010 sintéticos escritos diretamente na textura BGRA final por compute Metal, sem superfície intermediária ou blit; `tests/macos/p010_metal_compositor.rs` passou neste Mac.
- [x] Importar um fixture P010 alocado por CoreVideo/IOSurface nas duas faixas, manter ownership nativo, criar texturas R16/RG16 pelo `CVMetalTextureCache` e executar o compute Metal; `tests/macos/p010_core_video_import.rs` passou neste Mac.
- [x] Validar P010 produzido pelo decoder VideoToolbox neste Mac: HEVC Main10 foi decodificado por hardware para `CVPixelBuffer` P010 (`x420` solicitado), importado como planos R16/RG16 no Metal e processado por compute. A entrada do encoder é um fixture CoreVideo sintético; isso valida o output real do decoder, mas não uma câmera P010 nem metadata HDR/tone mapping. Evidência: [`p010-videotoolbox-roundtrip`](evidence/macos/p010-videotoolbox-roundtrip/2026-12-02/run-01.json).
- [x] Validar composição física de dois CVPixelBuffers da câmera em saída 640×360: três dispatches compute, sem blits e sem readback naquele caminho.
- [ ] **Parcial** Completar composição visual para fontes simultâneas independentes, layouts de reunião, coordenadas lógicas/HiDPI, crop/espelhamento, overlays, cantos arredondados, resize e sincronização de apresentação.
- [x] Fazer roundtrip VideoToolbox H.264 e HEVC Main de 24 frames por codec; encoder e decoder confirmaram aceleração por hardware neste Mac, sem perdas registradas.
- [ ] **Parcial** Validar sessões longas, renegociação, perfis e formatos adicionais, fallback software e estabilidade/desempenho do pipeline contínuo.
- [x] Registrar tempo GPU por command buffer concluído; o teste físico de composição confirmou 0,089 ms nesta amostra de dois frames NV12 (um command buffer, 3 dispatches), e `camera-benchmark` coletou 450 timings no pipeline câmera→Metal. Uma execução única continua exploratória, não baseline.
- [x] Caracterizar o cenário headless webcam C920 NV12 1920×1080 em build release com três medições equivalentes; CPU/GPU, throughput, memória, drops e ambiente estão registrados em [`PERFORMANCE_BASELINE.md`](PERFORMANCE_BASELINE.md) e nos JSONs de evidência.
- [ ] **Parcial** Publicar a baseline abrangente de captura/import/compute/preview, encode/decode, áudio e memória. Ainda faltam preview/capture→present, outras resoluções/formats, latência, energia e Instruments; métricas device-wide e RSS high-water têm as limitações descritas no relatório.

### Qualidade e integração macOS

- [x] Manter testes de plataforma em arquivos externos sob `native-media-engine/tests/macos/`; testes físicos/permissões são opt-in e ignorados pela suíte padrão.
- [x] Manter uma política de retry limitado e testada para indisponibilidade transitória de câmera, microfone, saída e system tap; cada tentativa tem limite e cleanup, e falhas definitivas de permissão/configuração não entram em retry. A adoção foi auditada nos testes físicos atuais.
- [x] Validar a árvore atual com `cargo test --workspace --all-targets --quiet` (sem falhas; 21 integrações físicas/permissão/janela ignoradas), `cargo fmt --all -- --check` e `cargo clippy --workspace --all-targets -- -D warnings`.
- [ ] **Parcial** Fechar os testes manuais `#[ignore]` compatíveis com este Mac. Câmera, preview, áudio, display, janela, app, Metal, compositor e VideoToolbox têm evidência física registrada; continuam abertos apenas os cenários parciais descritos acima e abaixo.

### Próximas validações macOS

1. Medir captura/import/compute em outros modos e resoluções da C920; exercitar fontes simultâneas independentes e completar captura→present, energia e Instruments. A descoberta passiva encontrou 33 modos; NV12 `640×480 420v` e YUYV `640×480 yuvs` foram entregues por AVFoundation com restauração do modo anterior. A composição física YUYV de duas tiles já consome frames novos em três rodadas de 100 amostras GPU; a repetição NV12 `1920×1080` e o benchmark YUYV `640×480` também têm três execuções registradas.
2. Validar primeiro consentimento, cancelamento, negação/revogação e recuperação de captura interrompida; seleção de display, janela e app pelo `SCContentSharingPicker` já entregou frame e encerrou corretamente.
3. Avançar lifecycle de permissões, desconexão/hotplug, formatos/cor, HiDPI e sessões longas.
4. Fechar playout contínuo/sincronização e os gates standalone restantes antes de considerar integração futura.

## Linux — checklists por perfil de desktop e áudio

Os quatro perfis abaixo são ambientes de validação distintos. Cada um repete os mesmos gates funcionais para que implementação, testes e evidências possam avançar de forma independente. Um `[x]` em um perfil não conclui o mesmo item nos outros três. Os testes de modelos/políticas executados no Mac continuam sendo evidência simulada, nunca runtime Linux.

Registre em cada execução a distro/versão, kernel, sessão (`Wayland`, `X11/Xorg`, `XWayland/mista` ou headless), desktop/compositor, servidor de áudio real, Portal/backend, versões dos serviços, GPU/driver e dispositivos. Repita os gates de sessão gráfica que se aplicarem a Wayland e X11; não combine evidências de sessões diferentes numa única marcação.

**Como classificar áudio:** o perfil Pulse requer um daemon PulseAudio real. Se o servidor Pulse for fornecido por `pipewire-pulse`, classifique a sessão como PipeWire e registre a compatibilidade Pulse separadamente. O perfil PipeWire requer conexão funcional ao grafo/servidor PipeWire; `pipewire-pulse` pode estar ativo como camada de compatibilidade sem mudar essa classificação. Não inicie ou reinicie serviços implicitamente durante os testes.

### Linux KDE + PulseAudio

Alvo: sessão KDE Plasma/KWin com daemon PulseAudio real (não `pipewire-pulse`). Marque cada gate somente com evidência coletada neste perfil.

#### Sessão, desktop e serviços

- [x] Identificar Wayland, X11/Xorg, XWayland/misto, headless, sessão desconhecida e variáveis inconsistentes comparando conexões/protocolos ativos com os hints de ambiente. Fixtures cobrem cada classificação e divergência; o probe KDE real confirmou XWayland sobre Wayland e hints consistentes.
- [x] Confirmar Plasma/KWin por conexão à sessão e owner D-Bus; distinguir KWin de GNOME/Mutter, wlroots e compositor desconhecido por probes e contratos. A sessão KDE da VM foi confirmada em execução.
- [x] Detectar owner do Portal, versão ScreenCast e backend ativo; exercitar consentimento, FD remoto, stream PipeWire e primeiro frame reais. Modelos cobrem Portal ausente, interface sem suporte/versão e negação, cancelamento, FD/node inválido, revogação e falha de transporte. D-Bus indisponível e timeout permanecem reportados como falhas recuperáveis pelo adapter.
- [ ] **Parcial** Confirmar daemon PulseAudio real, servidor/respondedor conectado e endpoints; distinguir `pipewire-pulse`, PipeWire nativo, ALSA e JACK sem iniciar serviços.
- [ ] **Pendente** Validar detecção e identidade do servidor em host KDE real, cobrindo Wayland e X11 quando disponíveis; fixtures no Mac não concluem este gate.

#### Tela, câmera, memória e GPU

- [x] Exercitar XDG ScreenCast Portal → consentimento/picker → FD PipeWire → stream e primeiro frame em KDE/Wayland; a VM entregou frames reais no teste opt-in. Formato recebeu cópia CPU; importação DMA-BUF/GPU permanece em seu item próprio.
- [ ] **Parcial** Contratos cobrem Portal cancelado/negado, estágios de falha/timeout, FD ausente/inválido, stream inválido/interrompido, revogação e retry limitado. Captura inicial real passou; falta confirmar interrupção do stream de tela, nova sessão e consentimento Portal após restart do PipeWire. A segunda tentativa ficou aguardando o seletor sem criar node.
- [ ] **Parcial** Capturar câmera V4L2 single-planar via MMAP, negociar formatos e contabilizar cópias CPU; a rota/testes de formato e erro existem, mas falta validar captura de câmera física Linux neste perfil.
- [ ] **Pendente** Implementar e validar câmera PipeWire, V4L2 multi-planar e DMA-BUF, com hotplug, device ocupado/removido e formatos incompatíveis.
- [ ] **Parcial** Inventariar Vulkan e classificar memória SPA `MemPtr`/`MemFd`/`DmaBuf`/`MemId`; inventário não comprova import GPU.
- [ ] **Pendente** Importar DMA-BUF validando planos, formato/modifier, identidade do device, export/import, fences e sincronização; contabilizar fallback e cópias.
- [ ] **Pendente** Validar captura X11 pelo Portal quando disponível e alternativas autorizadas XComposite/XDamage/XShm, registrando readback/cópias CPU.

#### Áudio, codecs e recuperação

- [ ] **Parcial** Inventariar PulseAudio real, PipeWire/`pipewire-pulse`, ALSA e JACK; provar qual servidor atende este perfil e diferenciar protocolo Pulse do servidor ativo.
- [ ] **Pendente** Abrir/encerrar captura, reprodução e monitor/loopback pelo PulseAudio real; verificar clock, underflow/overflow, hotplug e recuperação.
- [ ] **Parcial** Enumerar devices/extensões Vulkan por GPU; extensão anunciada não prova importação ou pipeline ativo.
- [ ] **Pendente** Validar GPUs Intel/AMD/NVIDIA/software e drivers reais, importação de formatos, fences, perda/recuperação de device e fallback EGL/CPU.
- [ ] **Pendente** Implementar/validar encode/decode VA-API/NVENC/NVDEC conforme device/driver/perfil e registrar fallback software.
- [ ] **Pendente** Exercitar troca de monitor, suspend/resume, hotplug e reinício de Portal/PipeWire/GPU/servidor Pulse em host real.

#### Testes e evidência

- [x] Manter cenários Linux em arquivos externos sob `native-media-engine/tests/linux/`; testes executados no Mac não contam como runtime Linux.
- [ ] **Parcial** Completar cobertura simulada de combinações e falhas do `AGENTS.md` da engine e de `TEST_MATRIX.md`.
- [ ] **Implementado; execução real pendente** Executar adapter e integrações neste perfil; registrar ambiente completo, comando, resultado e evidência em `TEST_MATRIX.md`.
- [ ] **Pendente** Executar Portal/tela, câmera, PulseAudio, GPU e codecs em KDE real, separando resultados Wayland e X11.

### Linux KDE + PipeWire

Alvo: sessão KDE Plasma/KWin com PipeWire ativo como servidor/grafo nativo de mídia. Registre separadamente se `pipewire-pulse` também atende clientes Pulse.

#### Sessão, desktop e serviços

- [x] Identificar Wayland, X11/Xorg, XWayland/misto, headless, sessão desconhecida e divergências de ambiente por conexões e protocolos ativos. Modelos cobrem as classificações e inconsistências; Fedora 45 `aarch64`, kernel `7.2.11-300.fc45.aarch64`, confirmou Wayland + XWayland ativos (`XWAYLAND` presente), sessão `XWayland` e hints consistentes. `cargo test -p superiorteams-media-engine-tests --test linux_runtime_detection` passou (28/28); probe live KDE/PipeWire também passou.
- [x] Confirmar Plasma/KWin por owner D-Bus e probes da sessão; distinguir KDE dos owners GNOME e anúncio wlroots. O probe live confirmou `org.kde.KWin` e `Kde`; os contratos de compositor passaram (6/6) e o ambiente Wayland foi inspecionado com `kde-mcp-wayland`.
- [x] Detectar configuração Portal, interface/versão ScreenCast e backend KDE selecionado; resolver `portals.conf`/`kde.portal` e confirmar owner ativo `org.freedesktop.impl.portal.desktop.kde` sem iniciar serviços. Fedora 45 reportou backend `kde`, ScreenCast v6 e serviço presente; seis contratos cobrem prioridade, fallback, wildcard e backend indisponível. O teste gráfico Portal→PipeWire recebeu FD remoto, conectou ao node escolhido e entregou frames com dimensões e payload. GNOME/wlroots e indisponibilidade do barramento seguem fora da validação deste perfil.
- [x] Confirmar conexão ao PipeWire nativo, identidade do core (`name`/`version`), registry e nodes; relatório da VM confirmou esses dados. Contratos distinguem conexão recusada e registry vazio; teste real reiniciou o serviço enquanto a captura de áudio estava ativa, removeu/recriou o grafo e o adapter reconectou ao source com retry limitado.
- [ ] **Parcial** Validar detecção e identidade do servidor em host KDE real nas sessões Wayland e X11. Fedora 45 `aarch64` confirmou KWin/Wayland, Portal v6 e PipeWire, incluindo recuperação após restart; runtime X11 segue pendente.

#### Tela, câmera, memória e GPU

- [x] Exercitar XDG ScreenCast Portal → picker → FD PipeWire → stream e frames em KDE/Wayland. `linux_portal_screen_capture::portal_picker_connects_pipewire_and_delivers_real_screen_frames` passou na sessão Fedora 45: node PipeWire não zero, frames recebidos, bytes de payload não zero e dimensões válidas; frames foram mapeados para memória CPU. Isso valida captura funcional neste runtime, não DMA-BUF, GPU ou zero-copy.
- [ ] **Parcial** Cobrir Portal cancelado/negado, `Start` falho, FD ausente/inválido, stream inválido e revogação. A recuperação real após reinício do PipeWire passou: com `Stream/Input/Video` ativo, o teste reiniciou `pipewire.service`, observou `recovery_attempts=1` e recebeu frames após uma nova sessão Portal; não foi observado um diálogo de consentimento novo. Retry limitado tem evidência de runtime; negação/revogação e demais falhas continuam cobertas apenas por contratos.
- [x] Capturar câmera UVC real V4L2 single-planar por MMAP, negociar formato e contabilizar cópias CPU. Em `/dev/video1` (VMware Virtual USB Video Device), o CLI recebeu 93 frames YUYV 160×90 em 3 s, sem frames rejeitados; copiou 2.678.400 bytes e encerrou limpo. O teste opt-in de integração também passou.
- [x] Capturar vídeo da câmera física pela fonte PipeWire `Video/Source`. No node 84 correspondente a `/dev/video1` (VMware Virtual USB Video Device), o teste opt-in passou; o CLI recebeu 39 frames YUY2 160×90 em 3 s, 1.123.200 bytes, todos em `MemFd`, com timestamps PipeWire, zero cópias com falha e zero buffers malformados. A fila reteve até 4 frames e substituiu 35 antigos. O adapter agora negocia explicitamente parâmetros SPA de buffers e metadados após o formato; os pixels ainda são copiados para memória CPU, portanto não há validação GPU/zero-copy.
- [ ] **Parcial** Implementar e validar V4L2 multi-planar, DMA-BUF, hotplug, device ocupado/removido e formatos incompatíveis. A fonte sintética GStreamer PipeWire continua como evidência separada (59 buffers NV12 em 2 s); esses casos físicos ainda não foram exercitados.
- [ ] **Parcial** Inventariar Vulkan e classificar memória SPA `MemPtr`/`MemFd`/`DmaBuf`/`MemId`; inventário não comprova import GPU.
- [ ] **Pendente** Importar DMA-BUF validando planos, formato/modifier, identidade do device, export/import, fences e sincronização; contabilizar fallback e cópias.
- [ ] **Pendente** Validar captura X11 pelo Portal quando disponível e alternativas autorizadas XComposite/XDamage/XShm, registrando readback/cópias CPU.

#### Áudio, codecs e recuperação

- [ ] **Parcial** Inventariar PipeWire nativo, `pipewire-pulse`, PulseAudio real, ALSA e JACK; provar qual servidor fornece o grafo deste perfil e quais compatibilidades estão ativas.
- [ ] **Parcial** Abrir/encerrar captura, reprodução e monitor/loopback pelo PipeWire nativo; verificar formatos, clock, underflow/overflow, hotplug e recuperação. Na VM, playback e monitor trocaram 144.000 frames e o tom apareceu no monitor; o stream de microfone entregou samples silenciosos. Dispositivos físicos e recuperação seguem pendentes.
- [ ] **Parcial** Enumerar devices/extensões Vulkan por GPU; extensão anunciada não prova importação ou pipeline ativo.
- [ ] **Pendente** Validar GPUs Intel/AMD/NVIDIA/software e drivers reais, importação de formatos, fences, perda/recuperação de device e fallback EGL/CPU.
- [ ] **Pendente** Implementar/validar encode/decode VA-API/NVENC/NVDEC conforme device/driver/perfil e registrar fallback software.
- [ ] **Pendente** Exercitar troca de monitor, suspend/resume, hotplug e reinício de Portal/PipeWire/GPU em host real.

#### Testes e evidência

- [x] Manter cenários Linux em arquivos externos sob `native-media-engine/tests/linux/`; testes executados no Mac não contam como runtime Linux.
- [ ] **Parcial** Completar cobertura simulada de combinações e falhas do `AGENTS.md` da engine e de `TEST_MATRIX.md`.
- [x] Executar a suíte externa na VM Fedora 45 `aarch64` com KDE/Wayland e PipeWire: 168 aprovados, 0 falhas e 10 ignorados. A GPU reportada foi `llvmpipe`; isso não valida aceleração física.
- [ ] **Parcial** Executar Portal/tela, câmera, PipeWire, GPU e codecs em KDE real, separando resultados Wayland e X11. Portal/tela, PipeWire de áudio e câmeras por V4L2 single-planar e PipeWire físico passaram em Wayland/XWayland. Recuperação do Portal com novo consentimento, V4L2 multi-planar, DMA-BUF/GPU física e codecs seguem pendentes. X11 puro não está disponível nesta VM.

### Linux GNOME + PulseAudio

Alvo: sessão GNOME Shell/Mutter com daemon PulseAudio real (não `pipewire-pulse`). Marque cada gate somente com evidência coletada neste perfil.

#### Sessão, desktop e serviços

- [ ] **Parcial** Identificar Wayland, X11/Xorg, XWayland/misto, headless, sessão desconhecida e variáveis de ambiente inconsistentes por evidência de conexão/protocolo.
- [ ] **Parcial** Confirmar GNOME Shell/Mutter por sessão e owner D-Bus; distinguir a sessão alvo de Plasma/KWin, wlroots ou compositor desconhecido.
- [ ] **Parcial** Detectar Portal, interfaces/versões e backend efetivamente ativo; cobrir serviço ausente, interface insuficiente, D-Bus indisponível, timeout e falha.
- [ ] **Parcial** Confirmar daemon PulseAudio real, servidor/respondedor conectado e endpoints; distinguir `pipewire-pulse`, PipeWire nativo, ALSA e JACK sem iniciar serviços.
- [ ] **Pendente** Validar detecção e identidade do servidor em host GNOME real, cobrindo Wayland e X11 quando disponíveis; fixtures no Mac não concluem este gate.

#### Tela, câmera, memória e GPU

- [ ] **Implementado; execução real pendente** Exercitar XDG ScreenCast Portal → consentimento/picker → FD PipeWire → stream e primeiro frame em GNOME/Wayland.
- [ ] **Parcial** Cobrir Portal cancelado/negado, `Start` falho, FD ausente/inválido, stream inválido/interrompido e revogação; comprovar retry limitado e novo consentimento.
- [ ] **Parcial** Capturar câmera V4L2 single-planar via MMAP, negociar formatos e contabilizar cópias CPU; a rota/testes de formato e erro existem, mas falta validar captura de câmera física Linux neste perfil.
- [ ] **Pendente** Implementar e validar câmera PipeWire, V4L2 multi-planar e DMA-BUF, com hotplug, device ocupado/removido e formatos incompatíveis.
- [ ] **Parcial** Inventariar Vulkan e classificar memória SPA `MemPtr`/`MemFd`/`DmaBuf`/`MemId`; inventário não comprova import GPU.
- [ ] **Pendente** Importar DMA-BUF validando planos, formato/modifier, identidade do device, export/import, fences e sincronização; contabilizar fallback e cópias.
- [ ] **Pendente** Validar captura X11 pelo Portal quando disponível e alternativas autorizadas XComposite/XDamage/XShm, registrando readback/cópias CPU.

#### Áudio, codecs e recuperação

- [ ] **Parcial** Inventariar PulseAudio real, PipeWire/`pipewire-pulse`, ALSA e JACK; provar qual servidor atende este perfil e diferenciar protocolo Pulse do servidor ativo.
- [ ] **Pendente** Abrir/encerrar captura, reprodução e monitor/loopback pelo PulseAudio real; verificar clock, underflow/overflow, hotplug e recuperação.
- [ ] **Parcial** Enumerar devices/extensões Vulkan por GPU; extensão anunciada não prova importação ou pipeline ativo.
- [ ] **Pendente** Validar GPUs Intel/AMD/NVIDIA/software e drivers reais, importação de formatos, fences, perda/recuperação de device e fallback EGL/CPU.
- [ ] **Pendente** Implementar/validar encode/decode VA-API/NVENC/NVDEC conforme device/driver/perfil e registrar fallback software.
- [ ] **Pendente** Exercitar troca de monitor, suspend/resume, hotplug e reinício de Portal/PipeWire/GPU/servidor Pulse em host real.

#### Testes e evidência

- [x] Manter cenários Linux em arquivos externos sob `native-media-engine/tests/linux/`; testes executados no Mac não contam como runtime Linux.
- [ ] **Parcial** Completar cobertura simulada de combinações e falhas do `AGENTS.md` da engine e de `TEST_MATRIX.md`.
- [ ] **Implementado; execução real pendente** Executar adapter e integrações neste perfil; registrar ambiente completo, comando, resultado e evidência em `TEST_MATRIX.md`.
- [ ] **Pendente** Executar Portal/tela, câmera, PulseAudio, GPU e codecs em GNOME real, separando resultados Wayland e X11.

### Linux GNOME + PipeWire

Alvo: sessão GNOME Shell/Mutter com PipeWire ativo como servidor/grafo nativo de mídia. Registre separadamente se `pipewire-pulse` também atende clientes Pulse.

#### Sessão, desktop e serviços

- [ ] **Parcial** Identificar Wayland, X11/Xorg, XWayland/misto, headless, sessão desconhecida e variáveis de ambiente inconsistentes por evidência de conexão/protocolo.
- [ ] **Parcial** Confirmar GNOME Shell/Mutter por sessão e owner D-Bus; distinguir a sessão alvo de Plasma/KWin, wlroots ou compositor desconhecido.
- [ ] **Parcial** Detectar Portal, interfaces/versões e backend efetivamente ativo; cobrir serviço ausente, interface insuficiente, D-Bus indisponível, timeout e falha.
- [ ] **Parcial** Confirmar conexão ao PipeWire nativo, identidade do servidor, registry e nodes; cobrir conexão recusada, registry vazio, node removido/recriado e reinício.
- [ ] **Pendente** Validar detecção e identidade do servidor em host GNOME real, cobrindo Wayland e X11 quando disponíveis; fixtures no Mac não concluem este gate.

#### Tela, câmera, memória e GPU

- [ ] **Implementado; execução real pendente** Exercitar XDG ScreenCast Portal → consentimento/picker → FD PipeWire → stream e primeiro frame em GNOME/Wayland.
- [ ] **Parcial** Cobrir Portal cancelado/negado, `Start` falho, FD ausente/inválido, stream inválido/interrompido e revogação; comprovar retry limitado e novo consentimento.
- [ ] **Parcial** Capturar câmera V4L2 single-planar via MMAP, negociar formatos e contabilizar cópias CPU; a rota/testes de formato e erro existem, mas falta validar captura de câmera física Linux neste perfil.
- [ ] **Pendente** Implementar e validar câmera PipeWire, V4L2 multi-planar e DMA-BUF, com hotplug, device ocupado/removido e formatos incompatíveis.
- [ ] **Parcial** Inventariar Vulkan e classificar memória SPA `MemPtr`/`MemFd`/`DmaBuf`/`MemId`; inventário não comprova import GPU.
- [ ] **Pendente** Importar DMA-BUF validando planos, formato/modifier, identidade do device, export/import, fences e sincronização; contabilizar fallback e cópias.
- [ ] **Pendente** Validar captura X11 pelo Portal quando disponível e alternativas autorizadas XComposite/XDamage/XShm, registrando readback/cópias CPU.

#### Áudio, codecs e recuperação

- [ ] **Parcial** Inventariar PipeWire nativo, `pipewire-pulse`, PulseAudio real, ALSA e JACK; provar qual servidor fornece o grafo deste perfil e quais compatibilidades estão ativas.
- [ ] **Pendente** Abrir/encerrar captura, reprodução e monitor/loopback pelo PipeWire nativo; verificar formatos, clock, underflow/overflow, hotplug e recuperação.
- [ ] **Parcial** Enumerar devices/extensões Vulkan por GPU; extensão anunciada não prova importação ou pipeline ativo.
- [ ] **Pendente** Validar GPUs Intel/AMD/NVIDIA/software e drivers reais, importação de formatos, fences, perda/recuperação de device e fallback EGL/CPU.
- [ ] **Pendente** Implementar/validar encode/decode VA-API/NVENC/NVDEC conforme device/driver/perfil e registrar fallback software.
- [ ] **Pendente** Exercitar troca de monitor, suspend/resume, hotplug e reinício de Portal/PipeWire/GPU em host real.

#### Testes e evidência

- [x] Manter cenários Linux em arquivos externos sob `native-media-engine/tests/linux/`; testes executados no Mac não contam como runtime Linux.
- [ ] **Parcial** Completar cobertura simulada de combinações e falhas do `AGENTS.md` da engine e de `TEST_MATRIX.md`.
- [ ] **Implementado; execução real pendente** Executar adapter e integrações neste perfil; registrar ambiente completo, comando, resultado e evidência em `TEST_MATRIX.md`.
- [ ] **Pendente** Executar Portal/tela, câmera, PipeWire, GPU e codecs em GNOME real, separando resultados Wayland e X11.

## Windows 11 — implementação e validações desta etapa

macOS é o foco atual de implementação da engine (D-019). Os itens Windows e Linux permanecem no checklist com o estado e a evidência já registrados; não iniciar incrementos nesses adapters nesta fase. Cada item continua pendente até cumprir implementação e validação exigidas; build ou cross-compilation não comprova runtime, hardware ou driver.

### APIs e adapters

- [x] **Validado em 02/12/2026** Implementar inventário passivo de câmeras e MFTs H.264/HEVC com Media Foundation. `MFEnumDeviceSources` e `MFTEnumEx` foram executados no host Windows; o relatório distingue MFTs anunciados de codecs ativos e preserva HRESULTs de falhas. Nenhuma fonte, MFT ou stream foi ativada.
- [ ] **Parcial — captura e sessões H.264 implementadas; captura real e GPU pendentes** O adapter tem captura assíncrona pelo Source Reader, seleção explícita por symbolic link/formato nativo, retenção de `IMFSample` no GIT e inspeção de texturas D3D11/LUID. As sessões MFT H.264/HEVC distinguem software/hardware e síncrono/assíncrono, usam eventos nativos em MFTs assíncronos, negociam tipos por direção e mantêm fila limitada. No Windows ARM64, o H.264 MFT síncrono de software codificou e decodificou frames NV12 sintéticos; hardware MFTs, HEVC ativo e captura física continuam sem validação neste host. Nenhum stream de câmera foi iniciado.
- [ ] **Parcial — adapter WGC compilado; captura real e fallback pendentes** O adapter Windows Graphics Capture para monitor/janela está implementado com superfícies D3D11 nativas, fila limitada, recriação explícita do frame pool e notificação terminal quando o alvo emite Closed. O probe nativo GraphicsCaptureSession::IsSupported retornou true no host Windows 11 Pro ARM64 e passaram três testes sem captura: dois contratos e o probe. Isso só confirma suporte anunciado pelo runtime, não entrega de frame. A captura real está opt-in/ignorada por exigir sessão interativa e consentimento; nenhuma tela foi capturada. Como WGC reportou suporte, nenhum fallback foi selecionado nesta VM; DXGI Desktop Duplication permanece sem implementação e deve ser reavaliado se a captura WGC falhar no hardware-alvo.
- [ ] **Pendente** Implementar WASAPI para captura, playback e loopback; reportar endpoint, clock, underflow/overflow, permissões e falhas.
- [ ] **Pendente** Implementar compositor D3D11/DXGI e compartilhamento de recursos com LUID, sincronização/fences e device loss observáveis; considerar D3D12 somente se medição justificar.
- [ ] **Pendente** Detectar runtime, formatos, permissões, codecs, adapters e fallbacks reais sem inferir uso ativo por build, vendor ou API enumerada.
- [ ] **Pendente** Cobrir remoção/troca de câmera e endpoint, cancelamento de picker, falha de driver, device GPU perdido, recuperação e sessão suspensa.

### Testes Windows

- [x] **Validado em 02/12/2026** Criar e executar `native-media-engine/tests/windows/media_foundation_inventory.rs`; a enumeração passiva nativa de câmeras e MFTs passou no Windows ARM64.
- [ ] **Parcial** A suíte completa do workspace passou no host Windows 11 Pro ARM64. tests/windows/graphics_capture.rs: 3 testes não intrusivos passaram (dois contratos e GraphicsCaptureSession::IsSupported=true); a captura real ficou ignorada por exigir consentimento/sessão interativa; media_foundation_camera_capture.rs: 1 contrato passou e a câmera física ficou ignorada; media_foundation_codecs.rs: roundtrip H.264 de software passou; media_foundation_inventory.rs: inventário nativo passou. Nenhum stream de câmera ou tela foi iniciado. Integrações físicas, WASAPI, D3D/DXGI ativo, permissões e recuperação continuam pendentes.
- [ ] **Pendente** Cobrir contratos específicos com providers/fakes sem hardware e manter integrações nativas separadas/opt-in.
- [ ] **Parcial** Executar a suíte no host Windows ARM64 foi validado em 02/12/2026; ainda falta um runner/CI Windows e executar as integrações físicas opt-in. Registrar versão, hardware, driver, endpoint/device e evidência de cada caminho ativo.

## Contratos comuns e conclusão da engine

- [x] Manter contratos neutros de capabilities, lifecycle, frames, áudio, codecs, seleção/transferência e filas em arquivos de `native-media-engine/tests/common/`.
- [ ] **Parcial** Fechar todos os branches puros do core: a última medição registrada no Mac foi 211/248 branches (85,08%); os contratos listados em `TEST_MATRIX.md` alcançaram cobertura completa, mas há branches ainda sem cobertura nos modelos Linux.
- [ ] **Pendente** Configurar/rodar CI real em macOS, Linux e Windows e registrar jobs por OS; a inspeção documentada não encontrou workflow de CI.
- [ ] **Pendente** Completar todos os gates standalone do [`MIGRATION_ROADMAP.md`](MIGRATION_ROADMAP.md) antes de qualquer integração com Tauri/Teams.

## Atualização cruzada obrigatória

Ao concluir uma feature, marque somente o checkbox correspondente ao SO e sincronize:

1. [`TEST_MATRIX.md`](TEST_MATRIX.md): teste, comando e evidência exata (mock, API aberta, stream ativo ou hardware real).
2. [`KNOWN_LIMITATIONS.md`](KNOWN_LIMITATIONS.md): remova ou ajuste a limitação que deixou de ser verdadeira.
3. [`MIGRATION_ROADMAP.md`](MIGRATION_ROADMAP.md): atualize fase/gate quando a mudança fechar uma entrega.
4. Documentação técnica da área (`ARCHITECTURE.md`, `PLATFORM_CAPABILITIES.md`, `NATIVE_RENDERING.md` ou performance) quando o contrato ou caminho mudar.

Não marque feature de Linux/Windows como concluída por teste executado no Mac. Não marque uma feature macOS como concluída por build se o critério exige câmera, permissão, picker, áudio ou GPU real.
