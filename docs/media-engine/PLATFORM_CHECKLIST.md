# Checklist de implementação por plataforma

**Atualizado em:** 2026-12-02

**Foco ativo:** Linux arm64 em KDE Plasma/Wayland com XDG Portal e PipeWire (D-015). A seção macOS mantém as execuções históricas e as mudanças recebidas no merge; novas fatias para macOS/Windows ficam adiadas enquanto este foco estiver ativo.

Este documento é o painel de acompanhamento por sistema. A `TEST_MATRIX.md` continua sendo a referência detalhada de cenários e comandos; `ARCHITECTURE.md` e `PLATFORM_CAPABILITIES.md` definem contratos e caminhos técnicos.

## Como marcar

- `[x]` Concluído: implementação e validação exigidas pelo item foram feitas no nível indicado.
- `[ ] **Parcial**`: há implementação ou teste, mas falta parte do critério descrito.
- `[ ] **Implementado; sem validação real**`: existe código ou teste simulado, mas falta execução no SO, sessão, hardware ou driver correspondente.
- `[ ] **Pendente**`: ainda não implementado ou validado.

Mocks, compilação cruzada e inventário passivo não contam como integração física. Ao concluir um item, mantenha a evidência concreta — comando, host, dispositivo e resultado — na descrição ou na matriz de testes. Não marque um item como concluído apenas porque o build passou.

## macOS

### Descoberta, permissões e sessão

- [x] Inventariar GPUs Metal, câmeras AVFoundation, endpoints CoreAudio e conteúdo ScreenCaptureKit sem iniciar streams nem pedir acesso.
- [ ] **Parcial** Solicitar acesso à câmera e microfone quando necessário. Os fluxos de autorização existem; a primeira apresentação, negação e revogação ainda não foram verificadas em estado TCC limpo.
- [ ] **Parcial** Detectar e recuperar mudança de sessão, suspensão/retomada e encerramento inesperado de serviço ou device.

### Câmera e vídeo local

- [x] Capturar câmera AVFoundation autorizada, entregar `CVPixelBuffer` NV12 e parar o stream; o teste físico também selecionou por `unique_id` e rejeitou ID obsoleto sem fallback.
- [x] Processar frames reais de câmera em Metal com fila limitada; a execução local processou 47 frames 1920×1080, e o teste físico confirmou três submissões simultâneas e backpressure no quarto frame.
- [x] Abrir preview AppKit + `CAMetalLayer`; a execução local apresentou 271 frames em 10 segundos sem rejeição ou backpressure.
- [ ] **Parcial** Validar formatos alternativos, câmera ocupada, desconexão/hotplug, troca de device, formatos de cor/HDR e liberação após falha.
- [ ] **Parcial** Exercitar resize, HiDPI, mudança de monitor e oclusão prolongada. Aspect fit/letterbox existe, mas esses cenários ainda não foram validados manualmente.

### Tela e janela

- [x] Capturar display selecionado por índice com ScreenCaptureKit e processar frames NV12 em Metal; teste físico local recebeu 56 frames em 2 segundos.
- [x] Capturar janela selecionada por `window_id` com AppKit inicializado na thread principal; o teste físico recebeu frame NV12 e encerrou, e o CLI consumiu quatro frames em dois segundos.
- [ ] **Implementado; sem validação real** `SCContentSharingPicker` nativo com `--pick` seleciona display, app ou janela e inicia um stream ScreenCaptureKit. O runner abre uma janela host e espera clique explícito para apresentar o picker; o teste `test/macos/screen_content_picker.rs` aguarda selecionar uma fonte real e confirmar primeiro frame/stop. Abrir a janela host, sem o seletor e a stream, não conta como validação.
- [ ] **Parcial** Validar primeira concessão/negação/revogação de Screen Recording, cancelamento do picker e recuperação de stream interrompido. `--pick` pede uma seleção explícita do usuário; as rotas diretas `--display`/`--window` continuam exigindo autorização já concedida.
- [ ] **Pendente** Capturar áudio associado à tela/stream quando requerido; hoje o áudio do sistema é uma rota CoreAudio separada.

### Microfone, reprodução e áudio do sistema

- [x] Capturar ao menos um bloco F32 do microfone autorizado por HAL Audio Unit e encerrar sem erro. O teste físico atual passou após consentimento TCC; a execução histórica capturou 187 blocos em dois segundos.
- [ ] **Parcial** Validar duração longa, formatos/taxas/canais alternativos, ausência/ocupação do device, hotplug e negação/revogação de permissão.
- [x] Submeter áudio F32 ao sink CoreAudio; o teste físico conferiu callbacks, frames consumidos, underrun silencioso e stop idempotente.
- [x] Validar retorno acústico entre o sink CoreAudio e o microfone físico padrão. `test/macos/audio_acoustic_loopback.rs` detectou 440 Hz no MacBook Pro: saída “Alto-falantes (MacBook Pro)” → microfone “Microfone (MacBook Pro)”, 48 kHz, 24.000 frames enviados, 32.256 capturados, amplitude de sinal 0,01482 e baseline 0,00055.
- [ ] **Pendente** Medir latência e glitches do loopback acústico e repetir em outros dispositivos; CPU/energia fazem parte da baseline de performance, ainda não coletada.
- [x] Capturar o tom de 440 Hz do playback pelo CoreAudio process tap, validar amostras/timestamps e consumo da fila, e parar corretamente após consentimento TCC.
- [ ] **Parcial** Validar o system tap em outros dispositivos/versões suportadas, sessão longa, revogação e falhas durante inicialização/cleanup.
- [ ] **Pendente** Playout contínuo conectado ao decoder, sincronização A/V, resampling, AEC, VAD, denoise e AGC.

### GPU, codecs e composição

- [x] Importar planos `CVPixelBuffer` via `CVMetalTextureCache` e executar compute NV12→BGRA sem readback no caminho físico testado.
- [ ] **Parcial** Tratar metadata de cor e full/limited range. Há seleção por attachments/fourcc e fallback contado; tone mapping HDR e validação PQ/HLG ainda faltam.
- [x] Criar VideoToolbox H.264 e HEVC Main encode/decode com aceleração de hardware confirmada e importar frames decodificados em Metal; o teste físico processou 24 frames consecutivos por codec, sem perdas, erros ou backpressure nas filas.
- [ ] **Parcial** Validar sequências prolongadas, renegociação, perfis/formatos variados, fallback software e desempenho/consumo do pipeline contínuo.

- [x] Compositor GPU Mac de múltiplas fontes NV12: saída BGRA privada limitada a 256 MiB, até nove tiles físicos, aspect fit, regiões sem conteúdo em preto e retenção dos `CVPixelBuffer` até a conclusão Metal. Testes sintéticos e físico passaram; o teste real compôs dois frames NV12 da câmera em 640×360, com três dispatches compute (limpeza + dois tiles), zero blits e zero readbacks.
- [ ] **Parcial** Completar o compositor visual: fontes simultâneas independentes, layouts de reunião, coordenadas lógicas/HiDPI, crop/espelhamento, sobreposições, arredondamento, resize/troca de monitor e sincronização de apresentações.
- [ ] **Pendente** Publicar baseline de performance reproduzível para captura, import, compute, encode, decode, áudio e memória.

### Testes macOS

- [x] Manter testes em arquivos externos sob `native-media-engine/test/macos/`; nenhum teste novo fica inline em código de produção.
- [x] Suíte padrão no Mac: `cargo test --workspace --all-targets --quiet` — 138 aprovados, 0 falhas, 14 integrações físicas ignoradas.
- [x] Formatação e lint no Mac: `cargo fmt --all -- --check` e `cargo clippy --workspace --all-targets -- -D warnings` passaram.
- [ ] **Parcial** Executar manualmente todos os testes físicos `#[ignore]` em cada host compatível. Câmera, saída CoreAudio, microfone, tap, display, janela, Metal e VideoToolbox já têm execuções físicas registradas; o picker nativo está implementado mas aguarda seleção real; os demais cenários parciais também continuam pendentes.

## Linux

### Descoberta e runtime

- [ ] **Parcial** Detectar Wayland, X11/Xorg, XWayland e sessão headless/desconhecida. Na VM Fedora 45, KWin/Wayland, Portal ScreenCast v6 e PipeWire foram observados; modelos de outros desktops ainda não validam esses ambientes.
- [ ] **Parcial** Classificar GNOME/Mutter, KDE/KWin, wlroots e owner D-Bus/Portal. KWin foi confirmado pelo owner D-Bus nesta VM; GNOME e wlroots seguem somente cobertos por modelos.
- [ ] **Parcial** Inspecionar versões/interfaces XDG Desktop Portal, PipeWire, PipeWire Pulse, PulseAudio, ALSA, JACK, V4L2 e Vulkan. Portal v6 e PipeWire foram sondados; capturas de áudio e fonte de vídeo PipeWire tiveram streams ativos, mas os probes não provam os outros backends.
- [ ] **Pendente** Exercitar revogação, cancelamento, FD inválido, serviço inacessível/reiniciado e recuperação numa sessão Linux real.

### Captura, áudio e GPU

- [ ] **Parcial** Capturar tela via XDG Portal → FD remoto PipeWire; sessão/request Portal foram criados, mas o picker não respondeu em 120 s e não entregou frames nesta VM. O callback copia buffers packed mapeados; DMA-BUF e cópia planar no caminho de tela permanecem pendentes.
- [ ] **Parcial** Capturar câmera V4L2 single-planar por MMAP e publicar frames CPU com cópias contabilizadas; faltam câmera física, hotplug e desconexão.
- [ ] **Parcial** A fonte PipeWire Video/Source copia NV12/P010/packed mapeados para uma fila CPU limitada; NV12 foi validado com produtor GStreamer sintético (59 buffers em 2 s). V4L2 multi-planar, câmera física, DMA-BUF, importação GPU e sincronização seguem pendentes.
- [ ] **Parcial** Inventariar Vulkan e contar tipos SPA `MemPtr`/`MemFd`/`DmaBuf`/`MemId`; falta provar importação DMA-BUF, modifiers, fences, render e identidade de device.
- [ ] **Parcial** Microfone PipeWire, captura do monitor e playback PipeWire foram executados na VM; testes verificaram 144.000 frames enviados/drenados com sinal no monitor. Samples de microfone ficaram silenciosos; PipeWire Pulse, PulseAudio real, ALSA e JACK ainda não foram exercitados como streams.
- [ ] **Pendente** Implementar e validar encode/decode acelerado por VA-API/NVENC/NVDEC, com fallback e driver ativos registrados.
- [ ] **Pendente** Validar fallback de captura X11, compositor, hotplug, troca de monitor, suspend/resume e perda/recuperação da GPU.

### Testes Linux

- [x] Manter cenários Linux em arquivos externos sob `native-media-engine/test/linux/`; modelos e contratos Linux executados no Mac permanecem rotulados como simulação.
- [x] Executar suíte externa Linux na VM Fedora 45 `aarch64`: 155 aprovados, 0 falhas e 7 ignorados; build e runtime de PipeWire foram executados no host Linux. O picker Portal segue sem resposta e a GPU é `llvmpipe`.
- [ ] **Parcial** Capturas de áudio PipeWire e fonte de câmera sintética foram executadas; executar `portal_screen_capture.rs` com picker responsivo, validar câmera física/V4L2 e testar áudio audível em dispositivo físico.

## Windows

### Descoberta e adapters

- [ ] **Pendente** Criar adapter Media Foundation para inventário/captura de câmera e encode/decode, preservando `IMFSample`/superfícies D3D quando compatíveis.
- [ ] **Pendente** Criar captura de tela/janela por Windows Graphics Capture e avaliar DXGI Desktop Duplication como fallback com evidência de seleção.
- [ ] **Pendente** Criar captura, reprodução e loopback WASAPI com endpoint, clock, underflow e permissões observáveis.
- [ ] **Pendente** Criar compositor D3D11/DXGI com compartilhamento de recursos, sincronização, LUID e device-loss explícitos; considerar D3D12 somente após medida.
- [ ] **Pendente** Implementar detecção runtime de adapters, formatos, permissões, codecs e fallbacks sem inferir uso ativo por build ou vendor.

### Testes Windows

- [ ] **Pendente** Criar testes específicos em arquivos externos sob `native-media-engine/test/windows/` para Media Foundation, WASAPI, WGC, D3D/DXGI, codecs, permissões, troca/remoção e falha de driver.
- [ ] **Pendente** Rodar suíte e integrações num runner/host Windows e distinguir testes de contrato, API iniciada e hardware real.

## Contratos comuns e regra de atualização

- [x] Contratos do core para capacidades, lifecycle, frames, áudio, codecs, métricas, planner e filas existem em `native-media-engine/test/common/` e executaram no Mac; isso valida somente o código compartilhado.
- [ ] **Parcial** Os contratos comuns `audio`, `capability`, `codec`, `frame`, `planner`, `session` e `video_queue` têm 100% dos branches no Mac. `media-core/src/linux.rs` está em 95/132 (72,0%) com fixtures; permanecem 37 branches da política Linux sem cobertura, fora do foco desta etapa.
- [x] Gerar relatório de cobertura do core no Mac: `cargo +nightly llvm-cov --workspace --all-targets --branch --summary-only --json --output-path /tmp/native-media-engine-coverage-final.json -q` — 211/248 branches (85,08%) e 1.199/1.444 linhas (83,03%). A medição inclui modelos Linux executados por fixtures no Mac; não comprova runtime Linux.
- [ ] **Pendente** Configurar e executar uma matriz CI macOS/Linux/Windows. A inspeção do repositório não encontrou configuração de CI; nenhum job desses sistemas rodou.

Ao concluir uma feature, atualize o checkbox do SO correspondente nesta página, o caso/comando/evidência em `TEST_MATRIX.md`, os limites em `KNOWN_LIMITATIONS.md` e a fase/gate em `MIGRATION_ROADMAP.md` quando aplicável. Se o código existir sem teste real, deixe a caixa desmarcada e descreva exatamente qual execução falta.
