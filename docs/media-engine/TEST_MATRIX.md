# Matriz de testes — Native Media Engine

**Status:** resultados históricos de Linux permanecem registrados abaixo; a validação desta etapa foca macOS. No Mac, inventário CoreAudio e captura de microfone HAL, além de captura ScreenCaptureKit por display, estão implementados. A última execução de `cargo test --workspace --all-targets` passou com 111 testes, nenhum falhou e 6 ficaram ignorados; `cargo clippy --workspace --all-targets -- -D warnings` passou. O teste externo Metal executa compute NV12→BGRA em entrada sintética. O teste de câmera→Metal, embora ignorado por padrão, foi executado manualmente: processou três frames reais e confirmou a backpressure no quarto. `camera-capture --metal-process` processou 47 frames reais. `camera-preview` abriu a janela AppKit e apresentou 271 frames reais 1920×1080 em 10 segundos, sem backpressure. `metal-self-test` valida preto/branco com readback diagnóstico. Testes de microfone e captura de tela permanecem ignorados e não executados. Inventários e testes de configuração não pedem permissão nem iniciam stream. Todos os testes ficam em arquivos externos sob `native-media-engine/test/`, separados em `common/`, `macos/`, `linux/` e `windows/`.

## Organização física obrigatória

Nenhum teste deve ficar inline em src/ nem em módulos de teste dentro do código de produção. Todos ficam sob native-media-engine/test/, com contratos comuns em common/ e testes específicos em linux/, macos/ e windows/. Casos de modelo Linux podem ser executados no Mac com fixtures; testes que chamem APIs Linux usam o alvo Linux e devem ser registrados separadamente.

## Níveis de evidência

| Nível | O que prova | Exemplo |
|---|---|---|
| Unitário | Regras puras do core e contratos, sem OS/device. | Estado de sessão, timestamps, formatos, filas, fallback e classificação de cópias. |
| Simulado/contract | O core reage a adapters falsos e falhas determinísticas. | Permissão negada, device removido, formato incompatível, timeout, GPU perdida. |
| Build/compile | Código condicionado a um target compila. | `cfg(target_os)` e crates/bindings específicos. Não prova runtime. |
| Integração de API | O adapter abre a API/dispositivo no sistema indicado. | AVFoundation enumera câmera; Portal abre sessão; WASAPI cria stream. |
| Hardware real | O fluxo usa dispositivo, codec, GPU ou compositor real. | Capturar, importar, processar e apresentar frames; confirmar encoder ativo. |
| Manual de plataforma | Permissões, UX do sistema, drivers e sessão gráfica reais. | Picker de screen capture, troca de monitor e suspensão/retomada. |

Cada resultado deve registrar OS/build, CPU, GPU e driver, sessão/compositor, dispositivo, versão da engine, configuração do stream, backend anunciado/probado/ativo, permissões e artefatos de diagnóstico. “Compile” e mock não podem ser apresentados como teste manual ou hardware.

## Cobertura por subsistema

| Área | Unitário/contract em Mac | Integração Mac disponível | Linux e Windows planejados |
|---|---|---|---|
| Lifecycle e estado | Transições, start/stop idempotente, cancelamento, erro e recuperação. | Abrir/fechar repetidamente o lab e streams. | Repetir contrato por adapter; testar encerramento e recursos pendentes. |
| Capability discovery | Combinações `Unknown/Advertised/Probed/Active/Failed`, prioridade e motivo. | Mac enumera GPUs Metal, câmeras AVFoundation e endpoints CoreAudio sem iniciar pipelines nem solicitar autorização. O estado TCC de câmera e microfone é lido sem prompt. | Linux parcial conforme evidência histórica abaixo; não é foco da fase atual. |
| Câmera | Lista vazia, formatos, seleção, hotplug e device ocupado via adapter simulado. | AVFoundation enumera sem pedir permissão; `MacCameraCapture` abre a câmera com autorização existente, entrega `CVPixelBuffer` nativo e encerra. Teste real executado no Mac atual: frames NV12 1920×1080, stop limpo. Troca, hotplug, recuperação e seleção de formato seguem pendentes. | Linux testa inventário vazio, acesso negado, dispositivo ocupado/desconectado, V4L2 formats e flags single/multi-planar/streaming. Adapter single-planar MMAP copia formatos raw suportados para frames CPU limitados; o teste físico permanece ignorado sem câmera. PipeWire source, multi-planar, DMA-BUF GPU e hotplug físico pendentes. Windows Media Foundation pendente. |
| Microfone/reprodução | Callback sem bloqueio, pool/filas limitados, overflow, clock e stop. | CoreAudio HAL Output Audio Unit captura entrada F32 intercalada com pool pré-alocado; limites/configuração têm testes externos. Captura real está como teste `#[ignore]` e não foi executada. Reprodução, seleção via UI/hotplug e loopback não implementados. | WASAPI; PipeWire/PulseAudio/ALSA conforme detecção; permanece fora do foco ativo. |
| Captura de sistema | Cancelamento, consentimento, erro do provider e stream fechado. | ScreenCaptureKit por display possui inventário/configuração e teste físico ignorado; seleção via picker, janela, áudio de sistema e execução manual ainda pendentes. | **Linux:** 16 cenários simulados para Wayland/XWayland, Portal, consentimento, cancelamento/negação/revogação, FD, stream inválido, first frame e fallback X11 (Composite/MIT-SHM/readback CPU); adapter real Portal/PipeWire compilado e testado no container. `linux/pipewire_buffer_memory.rs` testa tipos SPA e contagens; `linux/pipewire_stream_recovery.rs` testa estados de lifecycle e retry Portal limitado. O teste manual em `test/linux/portal_screen_capture.rs` abre o picker e exige receber frames; continua não executado sem sessão Linux gráfica.
| GPU e frame ownership | Formatos/bit depth, planos/stride, colorimetria, overflow/bounds, referência nativa, liberação, contrato `Send + Sync`, fila limitada, política drop-oldest e métricas. | AVFoundation CVPixelBuffer NV12 real → `CVMetalTextureCache` → compute NV12→BGRA; apresentação real em `CAMetalLayer` no Mac. Três frames em voo, retenção de lifetime e recusa do quarto foram testados. Fences explícitas ainda pendentes. | DXGI/D3D; DMA-BUF + Vulkan/EGL, modifiers, fences e import real. |
| Encode/decode | Negociação de formato/perfil, política e fallback com backend fake. | Sessões VideoToolbox e confirmação runtime de aceleração. | Media Foundation e VA-API/NVENC; resultado depende de SKU/driver. |
| Compositor/preview | Layout, sincronização e política sem depender do app. | `camera-preview` abre janela AppKit e CAMetalLayer, apresenta frames reais e encerra por botão ou `--seconds`. Resize e letterbox estão implementados; HiDPI, troca de monitor, resize manual e oclusão prolongada ainda exigem validação manual. | D3D/DirectComposition; Vulkan/EGL e integração à sessão gráfica real. |
| Resiliência | Falhas injetadas em qualquer nó, sem deadlock ou loop de fallback. | Permissão revogada, sleep/wake, câmera desconectada, device GPU perdido quando reproduzível. | Hotplug, suspend/resume, troca de monitor/GPU, portal cancelado e serviço reiniciado. |
| Performance/telemetria | Unidades e agregações de medidas, sem benchmarks afirmados por mocks. | Repetir cenário controlado e gerar relatório no Mac. | Baselines só após execução equivalente em hardware Linux/Windows. |

## Execução por plataforma

### macOS — primeira plataforma executada

- Rodar no Mac os testes unitários/simulados e inventários Metal/AVFoundation. A suíte padrão não abre a câmera; o teste hardware fica `#[ignore]` e foi executado manualmente após autorização.
- Captura local AVFoundation e pedido assíncrono de autorização estão implementados. O CLI `cargo run --bin media-engine-lab -- camera-capture --seconds 5 --metal-process` solicita autorização apenas se ainda não estiver decidida e processa NV12 em command buffers Metal assíncronos com até três frames pendentes. A execução no Mac recebeu/importou/processou 47 frames 1920×1080, sem rejeições, descartes ou frames pendentes no fim; não houve readback nem novo diálogo porque o TCC já retornou `authorized`. O teste físico opt-in submeteu três frames e observou a recusa do quarto.
- `cargo run --bin media-engine-lab -- camera-preview` abre a janela AppKit do lab e apresenta câmera em `CAMetalLayer`; `--device N` seleciona a câmera e `--seconds N` encerra automaticamente (por padrão, a janela fica aberta até ser fechada). A execução real de 10 segundos apresentou 271 frames 1920×1080 de 273 callbacks, sem rejeições, descartes ou backpressure. HiDPI, troca de monitor, resize manual, primeiro diálogo/negação de permissão e performance ainda não estão validados.
- Captura CoreAudio de microfone e inventário estão implementados; a captura real do microfone segue sem execução. ScreenCaptureKit inventaria displays e captura explicitamente um display selecionado por índice, sem picker nem pedido automático de permissão. O teste físico fica `#[ignore]`; ainda falta exercitar start/stop em display real e processar esses frames por Metal. `metal-self-test` verifica pixels sintéticos e `camera-capture --metal-process` cobre câmera→Metal no GPU. Próximos passos no Mac incluem captura ScreenCaptureKit autorizada, validação de resize/HiDPI/monitores, saída/loopback de áudio e VideoToolbox.
- Cobrir start/stop, troca e remoção de device, negação/cancelamento de permissão, formatos alternativos, resize e encerramento do lab.
- Não extrapolar resultado do Mac para Linux ou Windows.

### Linux — implementação em andamento

- Já existem sondas de sessão Wayland/X11/XWayland, Portal ScreenCast versão, PipeWire registry, Pulse server identity, placas ALSA, conexão JACK sem start, V4L2 capabilities/formats/flags e Vulkan physical devices. O adapter de câmera single-planar MMAP e os testes de contrato de formato/erro passam no container Linux; ainda é necessária câmera física para executar a integração ignorada.
- Teste de integração headless Linux arm64 executa os probes; isso não cobre sessões gráficas, permissões, GPU física, dispositivo de áudio/câmera nem stream.
- `screen-capture --seconds N` implementa XDG ScreenCast → FD PipeWire → stream PipeWire com limite temporal; `test/linux/portal_screen_capture.rs` abre o picker real, mas requer execução manual dentro de sessão gráfica Wayland/PipeWire. Comando: `cargo run --bin media-engine-lab -- screen-capture --seconds 5`.
- Para verificar recuperação manualmente, rode `screen-capture --seconds 30`, reinicie o serviço PipeWire da sessão em outro terminal enquanto captura, escolha novamente a tela se o Portal solicitar consentimento e confirme que o CLI reporta um retry limitado. Esse cenário não foi executado neste ambiente headless.
- Completar suites específicas para Portal session, streams de áudio/câmera/captura, VA-API/NVENC/NVDEC, DMA-BUF, hotplug e fallbacks.
- No Mac, executar apenas regras puras, mocks e testes de classificação que não aleguem execução de APIs Linux.
- Quando o usuário tiver host Linux, cobrir pelo menos um desktop Wayland com Portal e uma sessão X11; registrar GPU/driver, backend Portal e servidor de áudio reais. Matriz ampliada por GNOME/KDE/wlroots será desejável para cobertura, não um bloqueio inicial de desenvolvimento.

### Windows — implementação e validação manual futura

- Implementar suites comuns e específicas para Media Foundation, WASAPI, WGC, D3D/DXGI, codecs, permissões e recuperação de device.
- No Mac, executar apenas regras puras, mocks e verificações de código que não aleguem execução de APIs Windows.
- Quando houver host Windows, cobrir versões suportadas, device de câmera/áudio real, captura de janela/tela e confirmação do encoder/decoder selecionado no hardware testado.

## Regras de aprovação

- Todo fallback registra causa original e backend escolhido; teste deve verificar ambas as informações.
- Testes que exigem permissão ou interação humana são marcados como manuais, sem simular sucesso.
- Nenhum benchmark de performance usa mocks; comparar mesmo codec, resolução, FPS, formato e duração.
- Um teste específico de OS não executado nesse OS permanece `não executado`, ainda que passe em CI de outra plataforma.
- Linux e Windows podem ser desenvolvidos sem hosts físicos. A ausência desses hosts adia somente a evidência manual de hardware, que fica registrada para o usuário executar.
