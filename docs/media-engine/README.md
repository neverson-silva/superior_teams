# SuperiorTeams Native Media Engine — documentação

## Escopo atual

Esta pasta descreve o produto **SuperiorTeams Native Media Engine** como uma engine de mídia Rust independente da aplicação. A implementação standalone começou em `native-media-engine/`: o core de contratos/políticas e o CLI existem; no macOS o adapter enumera GPUs Metal e câmeras AVFoundation, captura frames autorizados em `CVPixelBuffer` nativo e importa seus planos para texturas Metal por `CVMetalTextureCache`. O laboratório oferece `camera-capture --metal` para exercitar o fluxo. No Linux há probes de sessão gráfica, Portal, PipeWire, Pulse/JACK, ALSA, V4L2 e Vulkan, além de seleção testada de candidatos de captura: Portal consentido em Wayland/XWayland e Portal preferido em X11, com fallback X11 explicitamente marcado como readback CPU. O adapter de câmera abre V4L2 single-planar por MMAP, negocia formatos raw compatíveis e entrega frames CPU em fila limitada, contabilizando os bytes copiados. Também existe um fluxo real XDG ScreenCast Portal → FD remoto PipeWire → stream PipeWire: o CLI abre o picker, recebe frames e reporta formato/dimensões/bytes sem reter pixels, importar DMA-BUF ou renderizar. Esses adapters compilam e passam seus testes em container Linux arm64 headless; câmera física e picker ainda precisam ser executados em Linux gráfico com dispositivos reais. Áudio, DMA-BUF/GPU, codecs e preview/renderização continuam pendentes; o adapter Windows ainda não foi implementado.

A engine será desenvolvida dentro deste repositório, mas em workspace Cargo próprio. Inicialmente não será embutida no app Tauri/React nem dependerá de Tauri, WebView, Graph, Zustand ou de serviços de chat. Será exercitada por um laboratório/harness próprio. A integração às chamadas Teams fica para depois.

Os testes da engine ficam exclusivamente em `native-media-engine/test/`, organizados em `common/` e diretórios por plataforma (`linux/`, `macos/`, `windows/`). Os testes de modelo Linux podem executar no Mac, mas isso não comprova integração de APIs Linux. A suíte padrão atual passa com 94 testes no Mac; três testes que precisam de câmera/permissão ficam ignorados por padrão para não abrir câmera ou diálogo automaticamente. Testes manuais no Mac capturaram frames NV12 1920×1080, importaram os dois planos para texturas Metal e encerraram o stream. `request_camera_access` retornou `authorized`; como a permissão já estava concedida, o macOS não exibiu um novo diálogo. A suíte Linux arm64 passa com 104 testes e deixa ignorados o teste de câmera física e o teste do picker Portal; o container não tem câmera, sessão gráfica, GPU física ou servidor de mídia.

O core também define o contrato comum de vídeo: formatos e profundidade de bits conhecidos, planos/strides validados, colorimetria, bounds de armazenamento CPU e retenção de recursos nativos por `Arc`. Em recursos nativos, cada plano pode ter endereço separado; offsets contíguos só são exigidos para buffers CPU. `VideoFrame` pode cruzar threads; cada adapter deve encapsular recursos thread-affine com ownership e despacho seguros. A fila tem capacidade fixa, não bloqueia esperando o consumidor e descarta o frame mais antigo sob backpressure, devolvendo-o ao adapter; a captura macOS encaminha a liberação para um canal limitado atendido pela thread de controle.

Para compilar e consultar capacidades, use o workspace `native-media-engine/`. No macOS, `cargo run --bin media-engine-lab -- camera-capture --seconds 5 --metal` solicita autorização se ainda estiver indeterminada e inicia o stream quando concedido. `--device N` seleciona o índice do inventário; `--metal` também importa cada frame para texturas Metal. Na execução mais recente, o acesso já estava autorizado; a câmera entregou 73 frames AVFoundation em 1920×1080 NV12, sem rejeições. Uma execução anterior também importou os dois planos NV12 em texturas Metal. Isso não submete comandos/shaders GPU, renderiza preview nem mede desempenho, e não comprova ausência total de cópias.

No Linux, `cargo run --bin media-engine-lab -- screen-capture --seconds 5` abre o seletor de tela/janela do Portal, recebe a stream PipeWire e reporta node, frames, bytes de payload, formato e contagem observada de blocos `MemPtr`/`MemFd`/`DmaBuf`/`MemId`/desconhecidos. O adapter não pede o mapeamento das alocações ao PipeWire nem lê pixels. Se uma stream ativa for interrompida, ele recria no máximo uma sessão Portal; o seletor do sistema pode aparecer novamente para consentimento. Requer uma sessão gráfica com XDG Desktop Portal e PipeWire. A contagem `DmaBuf` não prova importação para Vulkan/EGL, sincronização nem zero-copy; o picker e a recuperação real ainda precisam ser exercitados em Linux gráfico.

Para testar uma câmera Linux, use `cargo run --bin media-engine-lab -- camera-capture --seconds 5`. `--device N` seleciona uma câmera V4L2 que o inventário conseguiu abrir. O adapter usa MMAP single-planar, escolhe NV12/P010/YUYV/GREY conforme o device e publica frames CPU próprios; o relatório mostra bytes de cópia, frames rejeitados e descartes da fila. Multi-planar, DMA-BUF, importação Vulkan/EGL e stream real de câmera ainda não foram validados em hardware Linux; o teste físico está ignorado por padrão.

## Documentos

| Documento | Conteúdo |
|---|---|
| [AUDIT.md](AUDIT.md) | Estado observado no app atual: fontes, pipeline, dependências e limites da evidência. |
| [TECHNOLOGY_RESEARCH.md](TECHNOLOGY_RESEARCH.md) | Comparação inicial de transporte RTC, captura, GPU, áudio e renderização. |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Fronteiras do workspace standalone, subsistemas e fluxos alvo. |
| [PLATFORM_CAPABILITIES.md](PLATFORM_CAPABILITIES.md) | Matriz macOS/Windows/Linux, caminhos primários, fallbacks e evidências exigidas. |
| [BACKEND_SELECTION.md](BACKEND_SELECTION.md) | Detecção em runtime, política de seleção, fallback e diagnóstico. |
| [NATIVE_RENDERING.md](NATIVE_RENDERING.md) | Frames, buffers GPU, compositor nativo e futura integração à janela da aplicação. |
| [TEAMS_INTEROPERABILITY.md](TEAMS_INTEROPERABILITY.md) | Contratos existentes e gate posterior de compatibilidade Teams. |
| [PERFORMANCE_BASELINE.md](PERFORMANCE_BASELINE.md) | O que se sabe hoje e como coletar uma baseline real no Mac disponível. |
| [BENCHMARKS.md](BENCHMARKS.md) | Cenários e métricas para comparar caminhos equivalentes. |
| [TEST_MATRIX.md](TEST_MATRIX.md) | Cobertura implementada, integração por OS e validação manual pendente. |
| [MIGRATION_ROADMAP.md](MIGRATION_ROADMAP.md) | Fases da engine standalone; integração app como fase posterior. |
| [KNOWN_LIMITATIONS.md](KNOWN_LIMITATIONS.md) | Bloqueios de evidência, riscos de plataforma e itens ainda não validados. |
| [DECISIONS.md](DECISIONS.md) | Decisões aceitas/provisórias, alternativas, riscos e gates de confirmação. |

## Leitura de status

- **Observado:** comprovado pelos fontes atuais do app ou por documentação primária citada.
- **Planejado:** arquitetura desejada, ainda sem implementação.
- **Pendente de POC:** API/caminho plausível, mas integração e ownership de recursos ainda não validados.
- **Pendente de medição:** não há números confiáveis de performance.
- **Pendente de teste manual:** exige Windows/Linux com hardware e sessão gráfica reais; não será declarado validado por testes no Mac.

Não interpretar tabelas de stack como afirmação de que o código atual já usa essas tecnologias. A matriz separa o estado observado do destino planejado.
