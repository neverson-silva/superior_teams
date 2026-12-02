# Roadmap de features por sistema operacional

**Atualizado em:** 2026-12-02

**Foco de implementação atual:** Linux arm64 em KDE Plasma/Wayland com XDG Portal e PipeWire (D-015)

**Fonte de status por feature:** este documento

Este é o checklist vivo da engine: cada capacidade aparece sob o sistema operacional que a implementa. O [`MIGRATION_ROADMAP.md`](MIGRATION_ROADMAP.md) mantém as fases e os gates gerais; aqui fica o andamento concreto de cada feature. A decisão temporária D-015 prioriza Linux KDE/Wayland + Portal/PipeWire; os quatro perfis Linux mantêm andamento independente, e macOS/Windows continuam registrados no mesmo roadmap.

## Como atualizar o checklist

- `[x]` **Concluído:** código, testes e validação exigidos pela descrição foram feitos no sistema indicado; a evidência aparece junto ao item ou em [`TEST_MATRIX.md`](TEST_MATRIX.md).
- `[ ] **Parcial**`: parte da feature existe ou foi validada, mas resta o critério explicitado.
- `[ ] **Implementado; execução real pendente**`: código/testes existem, mas falta executar no SO, sessão, dispositivo, GPU ou driver exigido.
- `[ ] **Pendente**`: feature ainda não está implementada ou não tem a validação necessária.

Um mock, teste de política executado no Mac, cross-compilation, inventário passivo ou build não prova integração física em outro SO. Registre data, SO/versão, hardware, comando e resultado em `TEST_MATRIX.md`; depois marque aqui somente o item específico cuja evidência foi satisfeita. Preserve as alterações existentes e mantenha os testes em arquivos externos dentro de `native-media-engine/test/{common,macos,linux,windows}/`.

## macOS — implementação e validações registradas

### Descoberta, sessão e permissões

- [x] Inventariar GPUs Metal, câmeras AVFoundation, endpoints CoreAudio e displays/janelas ScreenCaptureKit sem iniciar streams nem pedir permissão.
- [x] Ler o estado de autorização TCC de câmera e microfone sem provocar prompt; inventários continuam passivos.
- [ ] **Parcial** Validar o ciclo completo de permissão da câmera e do microfone: estado indeterminado, concessão, negação, restrição e revogação em TCC limpo.
- [ ] **Parcial** Recuperar de mudança de sessão, sleep/wake, encerramento de serviço, remoção de dispositivo e perda do device GPU.

### Câmera, importação e preview

- [x] Selecionar câmera AVFoundation por `unique_id`, receber `CVPixelBuffer` NV12 e encerrar; ID obsoleto é recusado sem selecionar outra câmera.
- [x] Capturar câmera autorizada e encaminhar frames por fila limitada; testes físicos verificaram backpressure e liberação dos frames.
- [x] Importar planos NV12 com `CVMetalTextureCache` e processar frames reais em compute Metal, sem readback no caminho validado.
- [x] Manter preview AppKit + `CAMetalLayer` como prova visual opt-in; a execução registrada apresentou 271 frames reais durante 10 segundos. A engine e o novo benchmark não dependem dessa janela.
- [ ] **Parcial** Validar formatos alternativos, câmera ocupada/ausente, hotplug, desconexão, troca de câmera e liberação depois de falha parcial.
- [ ] **Parcial** Validar resize, HiDPI, mudança de monitor, oclusão e execução prolongada; o preview atual implementa aspect fit, mas estes cenários não foram comprovados manualmente.
- [ ] **Pendente** Validar metadata de cor/HDR, PQ/HLG e tone mapping; seleção por attachments/fourcc e fallback já existem, mas cobertura física ainda falta.

### Captura de display e janela

- [x] Capturar display selecionado pelo ScreenCaptureKit e processar frames NV12 via Metal; a execução física registrada recebeu 56 frames em 2 segundos.
- [x] Capturar janela selecionada por `window_id` com AppKit inicializado na thread principal; execução física recebeu frame NV12 e encerrou corretamente.
- [ ] **Implementado; execução real pendente** Validar `SCContentSharingPicker` (`--pick`): abrir o seletor do sistema, selecionar display/app/janela, receber primeiro frame e encerrar a stream. O runner aguarda seleção manual; abrir apenas a janela host não conclui o teste.
- [ ] **Parcial** Validar primeiro consentimento, cancelamento, negação/revogação de Screen Recording e recuperação de stream interrompida. Captura direta exige autorização já concedida.
- [ ] **Pendente** Sincronizar/capturar áudio associado à tela quando o caso de uso exigir; hoje a captura do áudio do sistema é uma rota separada.

### Microfone, playback e áudio do sistema

- [x] Capturar ao menos um bloco F32 intercalado do microfone autorizado por HAL Audio Unit e encerrar sem erro. Teste físico passou após concessão de TCC; a execução histórica capturou 187 blocos em 2 segundos.
- [x] Submeter áudio F32 ao sink CoreAudio com fila limitada; o teste confirmou callbacks, frames consumidos, underrun silencioso e stop idempotente.
- [x] Validar retorno acústico no MacBook Pro: tom de 440 Hz enviado aos alto-falantes e detectado pelo microfone, acima do baseline de silêncio.
- [x] Capturar pelo CoreAudio process tap o tom de playback, validar amostras/timestamps e encerrar corretamente após consentimento TCC.
- [ ] **Parcial** Validar duração longa, taxas/canais alternativos, ausência/ocupação/hotplug de endpoint, negação/revogação e cleanup após falha de inicialização.
- [ ] **Pendente** Medir latência e glitches do caminho acústico e repetir em outros dispositivos; CPU, energia e latência também entram na baseline pendente.
- [ ] **Pendente** Conectar playout contínuo ao decoder e implementar/validar sincronização A/V, resampling, AEC, VAD e denoise/AGC.

### GPU, composição e codecs

- [x] Compor fontes NV12 em uma textura BGRA privada Metal limitada a 256 MiB, até nove tiles físicos, retendo CVPixelBuffers até a conclusão.
- [x] Validar composição física de dois CVPixelBuffers da câmera em saída 640×360: três dispatches compute, sem blits e sem readback naquele caminho.
- [ ] **Parcial** Completar composição visual para fontes simultâneas independentes, layouts de reunião, coordenadas lógicas/HiDPI, crop/espelhamento, overlays, cantos arredondados, resize e sincronização de apresentação.
- [x] Fazer roundtrip VideoToolbox H.264 e HEVC Main de 24 frames por codec; encoder e decoder confirmaram aceleração por hardware neste Mac, sem perdas registradas.
- [ ] **Parcial** Validar sessões longas, renegociação, perfis e formatos adicionais, fallback software e estabilidade/desempenho do pipeline contínuo.
- [x] Registrar tempo GPU por command buffer concluído; o teste físico de composição confirmou 0,089 ms nesta amostra de dois frames NV12 (um command buffer, 3 dispatches), e `camera-benchmark` coletou 450 timings no pipeline câmera→Metal. Uma execução única continua exploratória, não baseline.
- [ ] **Pendente** Publicar baseline reproduzível para captura/import/compute/preview, encode/decode, áudio e memória, incluindo CPU/GPU, throughput, latência, drops e ambiente. Energia e análise detalhada por Instruments devem ser identificadas como não medidas até haver coleta real.

### Qualidade e integração macOS

- [x] Manter testes de plataforma em arquivos externos sob `native-media-engine/test/macos/`; testes físicos/permissões são opt-in e ignorados pela suíte padrão.
- [x] Manter uma política de retry limitado e testada para cenários físicos transientes de câmera, com cleanup entre tentativas; permissão negada ou seleção cancelada não deve virar retry infinito. Auditar a adoção dessa política nos demais testes físicos.
- [x] Validar a árvore atual com `cargo test --workspace --all-targets --quiet` (sem falhas; 14 integrações físicas/permissão ignoradas), `cargo fmt --all -- --check` e `cargo clippy --workspace --all-targets -- -D warnings`.
- [ ] **Parcial** Fechar os testes manuais `#[ignore]` compatíveis com este Mac. Câmera, preview, áudio, display, janela, Metal, compositor e VideoToolbox têm evidência física registrada; o picker aguarda seleção real, e os cenários parciais acima continuam abertos.

### Próximas validações macOS após o foco Linux atual

1. Repetir `camera-benchmark` em várias execuções equivalentes e cenários de resolução/formato; completar CPU/RSS/GPU/per-stage e energia/Instruments quando disponível.
2. Concluir a seleção real do `SCContentSharingPicker` e registrar primeiro frame/stop quando for possível fazer a seleção assistida.
3. Avançar lifecycle de permissões, desconexão/hotplug, formatos/cor, HiDPI e sessões longas.
4. Fechar playout contínuo/sincronização e os gates standalone restantes antes de considerar integração futura.

## Linux — checklists por perfil de desktop e áudio

Os quatro perfis abaixo são ambientes de validação distintos. Cada um repete os mesmos gates funcionais para que implementação, testes e evidências possam avançar de forma independente. Um `[x]` em um perfil não conclui o mesmo item nos outros três. Os testes de modelos/políticas executados no Mac continuam sendo evidência simulada, nunca runtime Linux.

Registre em cada execução a distro/versão, kernel, sessão (`Wayland`, `X11/Xorg`, `XWayland/mista` ou headless), desktop/compositor, servidor de áudio real, Portal/backend, versões dos serviços, GPU/driver e dispositivos. Repita os gates de sessão gráfica que se aplicarem a Wayland e X11; não combine evidências de sessões diferentes numa única marcação.

**Como classificar áudio:** o perfil Pulse requer um daemon PulseAudio real. Se o servidor Pulse for fornecido por `pipewire-pulse`, classifique a sessão como PipeWire e registre a compatibilidade Pulse separadamente. O perfil PipeWire requer conexão funcional ao grafo/servidor PipeWire; `pipewire-pulse` pode estar ativo como camada de compatibilidade sem mudar essa classificação. Não inicie ou reinicie serviços implicitamente durante os testes.

### Linux KDE + PulseAudio

Alvo: sessão KDE Plasma/KWin com daemon PulseAudio real (não `pipewire-pulse`). Marque cada gate somente com evidência coletada neste perfil.

#### Sessão, desktop e serviços

- [ ] **Parcial** Identificar Wayland, X11/Xorg, XWayland/misto, headless, sessão desconhecida e variáveis de ambiente inconsistentes por evidência de conexão/protocolo.
- [ ] **Parcial** Confirmar Plasma/KWin por sessão e owner D-Bus; distinguir a sessão alvo de GNOME/Mutter, wlroots ou compositor desconhecido.
- [ ] **Parcial** Detectar Portal, interfaces/versões e backend efetivamente ativo; cobrir serviço ausente, interface insuficiente, D-Bus indisponível, timeout e falha.
- [ ] **Parcial** Confirmar daemon PulseAudio real, servidor/respondedor conectado e endpoints; distinguir `pipewire-pulse`, PipeWire nativo, ALSA e JACK sem iniciar serviços.
- [ ] **Pendente** Validar detecção e identidade do servidor em host KDE real, cobrindo Wayland e X11 quando disponíveis; fixtures no Mac não concluem este gate.

#### Tela, câmera, memória e GPU

- [ ] **Implementado; execução real pendente** Exercitar XDG ScreenCast Portal → consentimento/picker → FD PipeWire → stream e primeiro frame em KDE/Wayland.
- [ ] **Parcial** Cobrir Portal cancelado/negado, `Start` falho, FD ausente/inválido, stream inválido/interrompido e revogação; comprovar retry limitado e novo consentimento.
- [ ] **Parcial** Capturar câmera V4L2 single-planar via MMAP, negociar formatos e contabilizar cópias CPU; a rota/testes de formato e erro existem, mas falta câmera Linux neste perfil.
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

- [x] Manter cenários Linux em arquivos externos sob `native-media-engine/test/linux/`; testes executados no Mac não contam como runtime Linux.
- [ ] **Parcial** Completar cobertura simulada de combinações e falhas do `AGENTS.md` da engine e de `TEST_MATRIX.md`.
- [ ] **Implementado; execução real pendente** Executar adapter e integrações neste perfil; registrar ambiente completo, comando, resultado e evidência em `TEST_MATRIX.md`.
- [ ] **Pendente** Executar Portal/tela, câmera, PulseAudio, GPU e codecs em KDE real, separando resultados Wayland e X11.

### Linux KDE + PipeWire

Alvo: sessão KDE Plasma/KWin com PipeWire ativo como servidor/grafo nativo de mídia. Registre separadamente se `pipewire-pulse` também atende clientes Pulse.

#### Sessão, desktop e serviços

- [ ] **Parcial** Identificar Wayland, X11/Xorg, XWayland/misto, headless, sessão desconhecida e variáveis de ambiente inconsistentes por evidência de conexão/protocolo.
- [ ] **Parcial** Confirmar Plasma/KWin por sessão e owner D-Bus; distinguir a sessão alvo de GNOME/Mutter, wlroots ou compositor desconhecido.
- [ ] **Parcial** Detectar Portal, interfaces/versões e backend efetivamente ativo; cobrir serviço ausente, interface insuficiente, D-Bus indisponível, timeout e falha.
- [ ] **Parcial** Confirmar conexão ao PipeWire nativo, identidade do servidor, registry e nodes; cobrir conexão recusada, registry vazio, node removido/recriado e reinício.
- [ ] **Parcial** Validar detecção e identidade do servidor em host KDE real, cobrindo Wayland e X11 quando disponíveis. Fedora 45 `aarch64` confirmou KWin/Wayland, Portal v6 e PipeWire; X11 e recuperação de serviços seguem pendentes.

#### Tela, câmera, memória e GPU

- [ ] **Implementado; execução real pendente** Exercitar XDG ScreenCast Portal → consentimento/picker → FD PipeWire → stream e primeiro frame em KDE/Wayland.
- [ ] **Parcial** Cobrir Portal cancelado/negado, `Start` falho, FD ausente/inválido, stream inválido/interrompido e revogação; comprovar retry limitado e novo consentimento.
- [ ] **Parcial** Capturar câmera V4L2 single-planar via MMAP, negociar formatos e contabilizar cópias CPU; a rota/testes de formato e erro existem, mas falta câmera Linux neste perfil.
- [ ] **Parcial** Implementar e validar câmera PipeWire, V4L2 multi-planar e DMA-BUF, com hotplug, device ocupado/removido e formatos incompatíveis. A rota PipeWire Video/Source recebeu 59 buffers NV12 em 2 s de uma fonte GStreamer sintética na VM; câmera física, multi-planar e DMA-BUF seguem pendentes.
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

- [x] Manter cenários Linux em arquivos externos sob `native-media-engine/test/linux/`; testes executados no Mac não contam como runtime Linux.
- [ ] **Parcial** Completar cobertura simulada de combinações e falhas do `AGENTS.md` da engine e de `TEST_MATRIX.md`.
- [x] Executar a suíte externa na VM Fedora 45 `aarch64` com KDE/Wayland e PipeWire: 155 aprovados, 0 falhas e 7 ignorados. A GPU reportada foi `llvmpipe`; isso não valida aceleração física.
- [ ] **Parcial** Executar Portal/tela, câmera, PipeWire, GPU e codecs em KDE real, separando resultados Wayland e X11. PipeWire de áudio e fonte de vídeo sintética foram exercitados; o picker Portal expirou sem resposta, não há câmera física validada e falta GPU física.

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
- [ ] **Parcial** Capturar câmera V4L2 single-planar via MMAP, negociar formatos e contabilizar cópias CPU; a rota/testes de formato e erro existem, mas falta câmera Linux neste perfil.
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

- [x] Manter cenários Linux em arquivos externos sob `native-media-engine/test/linux/`; testes executados no Mac não contam como runtime Linux.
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
- [ ] **Parcial** Capturar câmera V4L2 single-planar via MMAP, negociar formatos e contabilizar cópias CPU; a rota/testes de formato e erro existem, mas falta câmera Linux neste perfil.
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

- [x] Manter cenários Linux em arquivos externos sob `native-media-engine/test/linux/`; testes executados no Mac não contam como runtime Linux.
- [ ] **Parcial** Completar cobertura simulada de combinações e falhas do `AGENTS.md` da engine e de `TEST_MATRIX.md`.
- [ ] **Implementado; execução real pendente** Executar adapter e integrações neste perfil; registrar ambiente completo, comando, resultado e evidência em `TEST_MATRIX.md`.
- [ ] **Pendente** Executar Portal/tela, câmera, PipeWire, GPU e codecs em GNOME real, separando resultados Wayland e X11.

## Windows — backlog multiplataforma, sem implementação ativa nesta etapa

Windows permanece no escopo da engine, mas fora do foco de implementação atual. Não declarar suporte por código comum ou cross-compilation.

### APIs e adapters

- [ ] **Pendente** Implementar inventário, captura de câmera e codecs Media Foundation, preservando `IMFSample`/superfícies D3D quando compatíveis.
- [ ] **Pendente** Implementar Windows Graphics Capture para display/janela e avaliar DXGI Desktop Duplication como fallback com motivo observável.
- [ ] **Pendente** Implementar WASAPI para captura, playback e loopback; reportar endpoint, clock, underflow/overflow, permissões e falhas.
- [ ] **Pendente** Implementar compositor D3D11/DXGI e compartilhamento de recursos com LUID, sincronização/fences e device loss observáveis; considerar D3D12 somente se medição justificar.
- [ ] **Pendente** Detectar runtime, formatos, permissões, codecs, adapters e fallbacks reais sem inferir uso ativo por build, vendor ou API enumerada.
- [ ] **Pendente** Cobrir remoção/troca de câmera e endpoint, cancelamento de picker, falha de driver, device GPU perdido, recuperação e sessão suspensa.

### Testes Windows

- [ ] **Pendente** Criar testes externos sob `native-media-engine/test/windows/` para Media Foundation, WASAPI, WGC, D3D/DXGI, codecs, permissões e falhas/recuperação.
- [ ] **Pendente** Cobrir contratos específicos com providers/fakes sem hardware e manter integrações nativas separadas/opt-in.
- [ ] **Pendente** Executar suíte e integrações em runner/host Windows; registrar versão do Windows, hardware, driver, endpoint/device e evidência de cada caminho ativo.

## Contratos comuns e conclusão da engine

- [x] Manter contratos neutros de capabilities, lifecycle, frames, áudio, codecs, seleção/transferência e filas em arquivos de `native-media-engine/test/common/`.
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
