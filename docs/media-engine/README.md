# SuperiorTeams Native Media Engine — documentação

## Escopo atual

Esta pasta descreve o produto **SuperiorTeams Native Media Engine** como uma engine de mídia Rust independente da aplicação. A implementação standalone começou em `native-media-engine/`: o core de contratos/políticas e o CLI existem; no macOS o adapter enumera GPUs Metal, câmeras AVFoundation e endpoints CoreAudio. A câmera captura `CVPixelBuffer` nativo, importa seus planos via `CVMetalTextureCache`, converte NV12→BGRA por compute e pode apresentar diretamente numa janela AppKit com `CAMetalLayer`. A prévia física funcionou por 10 segundos no Mac, apresentando 271 frames da câmera. O microfone usa HAL Output Audio Unit e `AudioUnitRender`, com pool F32 pré-alocado, fila limitada e sem pedido automático de permissão. ScreenCaptureKit possui captura explícita de display, fila limitada e retenção de `CVPixelBuffer`, mas ainda não foi exercitada com captura física. A seleção é por índice de display, sem abrir o picker do sistema; captura de áudio de sistema também continua pendente. Linux/Windows permanecem documentados como alvos multiplataforma, mas o foco de implementação e validação desta etapa é macOS. Ainda faltam playback, loopback, codecs, composição de múltiplos participantes, preview de tela e processamento Metal de frames ScreenCaptureKit.

A engine será desenvolvida dentro deste repositório, mas em workspace Cargo próprio. Inicialmente não será embutida no app Tauri/React nem dependerá de Tauri, WebView, Graph, Zustand ou de serviços de chat. Será exercitada por um laboratório/harness próprio. A integração às chamadas Teams fica para depois.

Os testes da engine ficam exclusivamente em `native-media-engine/test/`, organizados em `common/` e diretórios por plataforma (`linux/`, `macos/`, `windows/`). Os testes de modelo Linux podem executar no Mac, mas isso não comprova integração de APIs Linux. Na validação padrão mais recente do workspace no Mac, 111 testes passaram, nenhum falhou e 6 ficaram ignorados por dependerem de hardware/permissão. O teste físico `test/macos/camera_metal_pipeline.rs` foi executado manualmente e processou três frames simultâneos da câmera pelo GPU, verificando backpressure e aposentadoria dos command buffers. `camera-preview` abriu a janela AppKit com CAMetalLayer e apresentou 271 frames reais em 10 segundos, sem backpressure. `camera-capture --metal-process` processou 47 frames reais sem readback; `metal-self-test` validou pixels preto/branco em entrada sintética com readback diagnóstico de 8 bytes. Inventários e testes comuns continuam sem iniciar streams ou solicitar acesso. A implementação ScreenCaptureKit ainda não teve captura física e seu teste segue ignorado. `request_camera_access` encontrou o estado `authorized`, então o macOS não exibiu novo diálogo. A execução Linux arm64 registrada anteriormente passou com 104 testes e ignorou câmera física e picker Portal; o container não tinha câmera, sessão gráfica, GPU física ou servidor de mídia. Nesta fase, a validação nova está concentrada no macOS.

O core também define o contrato comum de vídeo: formatos e profundidade de bits conhecidos, planos/strides validados, colorimetria, bounds de armazenamento CPU e retenção de recursos nativos por `Arc`. Em recursos nativos, cada plano pode ter endereço separado; offsets contíguos só são exigidos para buffers CPU. `VideoFrame` pode cruzar threads; cada adapter deve encapsular recursos thread-affine com ownership e despacho seguros. A fila tem capacidade fixa, não bloqueia esperando o consumidor e descarta o frame mais antigo sob backpressure, devolvendo-o ao adapter; a captura macOS encaminha a liberação para um canal limitado atendido pela thread de controle.

Para compilar e consultar capacidades, use o workspace `native-media-engine/`. No macOS, `cargo run --bin media-engine-lab -- camera-capture --seconds 5 --metal` solicita autorização se ainda estiver indeterminada e inicia o stream quando concedido. `--device N` seleciona o índice do inventário; `--metal` importa cada frame para texturas Metal. `--metal-process` também submete frames NV12 a command buffers Metal assíncronos, limita a três submissões pendentes e reporta outputs GPU aposentados/backpressure, sem fazer readback. Para abrir a prévia nativa, use `cargo run --bin media-engine-lab -- camera-preview`; a janela permanece aberta até fechá-la. `--device N` seleciona a câmera e `--seconds N` fecha a janela ao fim do intervalo. Esse comando importa o CVPixelBuffer, converte no GPU e apresenta direto em CAMetalLayer. `cargo run --bin media-engine-lab -- audio-capture --seconds 5` inicia o microfone padrão somente se TCC já estiver autorizado; o comando não solicita acesso. `cargo run --bin media-engine-lab -- screen-capture --display 0 --seconds 5 --metal` inicia explicitamente a captura do display selecionado quando Screen Recording já está autorizado; esse caminho não solicita acesso nem abre o picker, e `--metal` importa os frames recebidos. `cargo run --bin media-engine-lab -- metal-self-test` executa o compute NV12→BGRA em texturas sintéticas e faz readback diagnóstico de 8 bytes. Captura de áudio e ScreenCaptureKit ainda não foram executadas com hardware físico nesta etapa. Prévia de câmera validada por 10 segundos: 271 frames 1920×1080 apresentados, sem backpressure. Essa execução valida o caminho neste dispositivo, não é uma medição de performance.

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
