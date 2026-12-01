# Matriz de testes — Native Media Engine

**Status:** 94 testes passam e Clippy passa no Mac; 104 testes passam no container Linux arm64, com dois testes manuais ignorados (câmera V4L2 e picker Portal), e Clippy passa. A formatação Rust foi conferida no Mac. Três testes de hardware/permissão AVFoundation ficam ignorados na suíte padrão. O fluxo AVFoundation foi executado manualmente: a autorização já estava concedida, recebeu 73 frames NV12 1920×1080 sem rejeições; uma execução anterior importou os dois planos para texturas Metal e encerrou o stream. `request_camera_access` retornou `authorized`, então o macOS não mostrou outro diálogo; o primeiro diálogo e a negação ainda precisam ser exercitados com TCC indeterminado. Os 11 contratos de frame e 5 contratos da fila ficam em arquivos separados sob `common/`. A seleção Portal/X11 tem 16 cenários Linux simulados; `linux/pipewire_buffer_memory.rs` cobre tipos SPA/contagens e `linux/pipewire_stream_recovery.rs` cobre estados e a regra de retry limitado, sem afirmar restart real do serviço. `linux/v4l2_capture.rs` cobre layout de NV12/P010/YUYV/GREY, prioridades de negociação, classes de erro, nó ausente e capacidade zero; o teste de câmera real exige hardware Linux e continua ignorado. Picker Portal e recuperação real ainda não foram executados em host Linux gráfico. Áudio, codecs, DMA-BUF/GPU, comandos/shaders, render e adapter Windows ainda não estão implementados.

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
| Capability discovery | Combinações `Unknown/Advertised/Probed/Active/Failed`, prioridade e motivo. | Mac enumera GPUs Metal e câmeras AVFoundation sem abrir pipeline nem solicitar autorização. Áudio/captura/codec pendentes. | **Linux parcial:** Wayland/X11/XWayland, GNOME/KDE por D-Bus, wlroots por protocolo anunciado, extensões X11 (Composite/DAMAGE/MIT-SHM/RANDR/XFIXES), owner/version do Portal, PipeWire nodes, identidade Pulse, placas ALSA, conexão JACK sem iniciar servidor, V4L2 inventory/capabilities e Vulkan physical devices com versões API/driver e extensões anunciadas. Extensões externas para FD, DMA-BUF e DRM format modifier são inventariadas, mas isso não testa importação, formatos/modifiers, sincronização ou apresentação. O adapter Portal/PipeWire negocia uma stream raw; backend efetivo e tipo de memória ainda precisam de validação de host. |
| Câmera | Lista vazia, formatos, seleção, hotplug e device ocupado via adapter simulado. | AVFoundation enumera sem pedir permissão; `MacCameraCapture` abre a câmera com autorização existente, entrega `CVPixelBuffer` nativo e encerra. Teste real executado no Mac atual: frames NV12 1920×1080, stop limpo. Troca, hotplug, recuperação e seleção de formato seguem pendentes. | Linux testa inventário vazio, acesso negado, dispositivo ocupado/desconectado, V4L2 formats e flags single/multi-planar/streaming. Adapter single-planar MMAP copia formatos raw suportados para frames CPU limitados; o teste físico permanece ignorado sem câmera. PipeWire source, multi-planar, DMA-BUF GPU e hotplug físico pendentes. Windows Media Foundation pendente. |
| Microfone/reprodução | Callback sem bloqueio, ring buffer, overflow/underflow, clock e stop. | CoreAudio stream real, seleção e loop de duração. | WASAPI; PipeWire/PulseAudio/ALSA escolhido por detecção. |
| Captura de sistema | Cancelamento, consentimento, erro do provider e stream fechado. | ScreenCaptureKit/picker e Core Audio Taps onde suportado e permitido. | **Linux:** 16 cenários simulados para Wayland/XWayland, Portal, consentimento, cancelamento/negação/revogação, FD, stream inválido, first frame e fallback X11 (Composite/MIT-SHM/readback CPU); adapter real Portal/PipeWire compilado e testado no container. `linux/pipewire_buffer_memory.rs` testa tipos SPA e contagens; `linux/pipewire_stream_recovery.rs` testa estados de lifecycle e retry Portal limitado. O teste manual em `test/linux/portal_screen_capture.rs` abre o picker e exige receber frames; continua não executado sem sessão Linux gráfica.
| GPU e frame ownership | Formatos/bit depth, planos/stride, colorimetria, overflow/bounds, referência nativa, liberação, contrato `Send + Sync`, fila limitada, política drop-oldest e métricas. | CVPixelBuffer NV12 real → texturas Metal por plano via `CVMetalTextureCache`, executado no Mac. Comandos GPU, fences explícitas e preview pendentes. | DXGI/D3D; DMA-BUF + Vulkan/EGL, modifiers, fences e import real. |
| Encode/decode | Negociação de formato/perfil, política e fallback com backend fake. | Sessões VideoToolbox e confirmação runtime de aceleração. | Media Foundation e VA-API/NVENC; resultado depende de SKU/driver. |
| Compositor/preview | Layout, sincronização e política sem depender do app. | Janela/surface do lab, resize, HiDPI, monitor e encerramento. | D3D/DirectComposition; Vulkan/EGL e integração à sessão gráfica real. |
| Resiliência | Falhas injetadas em qualquer nó, sem deadlock ou loop de fallback. | Permissão revogada, sleep/wake, câmera desconectada, device GPU perdido quando reproduzível. | Hotplug, suspend/resume, troca de monitor/GPU, portal cancelado e serviço reiniciado. |
| Performance/telemetria | Unidades e agregações de medidas, sem benchmarks afirmados por mocks. | Repetir cenário controlado e gerar relatório no Mac. | Baselines só após execução equivalente em hardware Linux/Windows. |

## Execução por plataforma

### macOS — primeira plataforma executada

- Rodar no Mac os testes unitários/simulados e inventários Metal/AVFoundation. A suíte padrão não abre a câmera; o teste hardware fica `#[ignore]` e foi executado manualmente após autorização.
- Captura local AVFoundation e pedido assíncrono de autorização estão implementados. O CLI `cargo run --bin media-engine-lab -- camera-capture --seconds 5 --metal` solicita autorização quando ela ainda não foi decidida e registra frames consumidos, descartes, rejeições, formato e importação das texturas Metal. A execução mais recente abriu a câmera e recebeu 73 frames NV12 1920×1080; o TCC retornou `authorized`, então nenhum diálogo novo foi mostrado. Uma execução anterior importou os dois planos Metal e encerrou o stream. O primeiro diálogo/negação, preview e performance ainda não estão validados.
- Implementar e testar microfone, ScreenCaptureKit, comandos/shaders Metal, preview nativo e VideoToolbox em hardware; registrar permissões e capacidades realmente ativadas.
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
