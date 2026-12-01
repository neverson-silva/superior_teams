# Limitações e riscos conhecidos

**Status:** limitações da implementação incremental standalone. Ainda não há pipeline de mídia local completo.

## Limites de evidência

- O workspace, core de políticas, inventários Metal/AVFoundation no Mac, probes Linux e contrato comum de frame existem. A captura AVFoundation alimenta `VideoFrameQueue` com `CVPixelBuffer` nativo; o teste de hardware mais recente no Mac recebeu 73 frames NV12 1920×1080 sem rejeições. Uma execução anterior importou os dois planos para texturas Metal e encerrou o stream. `request_camera_access` pede autorização ao macOS de forma não bloqueante quando o estado é indeterminado. Neste Mac o estado já era `authorized`, então o SO não exibiu um novo diálogo; o fluxo de primeiro diálogo/negação ainda precisa ser testado em instalação sem decisão prévia. Linux tem câmera single-planar V4L2 MMAP com negociação de NV12/P010/YUYV/GREY; cada frame aceito é copiado para armazenamento CPU próprio e essa quantidade de bytes é relatada. Não há captura física Linux executada, suporte multi-planar, DMA-BUF importado, comandos/shaders GPU, preview, áudio ou encode/decode. A criação de texturas no Mac não prova pipeline GPU ativo, ausência de cópias ou zero-copy. O inventário Vulkan Linux registra `driverVersion` bruto, versão da API e nomes de extensões anunciadas; não decodifica formatos específicos do fabricante nem testa importação DMA-BUF/modifiers. O inventário Linux distingue `/dev` inacessível de varredura concluída sem câmera. Não há benchmarks nem medidas confiáveis de latência/consumo/qualidade.
- Linux tem um adapter Portal → PipeWire para abrir o picker e receber buffers durante um intervalo limitado; ele observa dimensões/formato/tamanho do payload e conta o tipo SPA de cada bloco recebido, sem pedir mmap, acessar pixels ou reter buffers. Uma interrupção depois do stream ativo inicia uma única sessão Portal nova e pode mostrar o picker novamente; erros de negociação inicial não são repetidos. Também existe captura de câmera V4L2 single-planar MMAP; testes de formato/erro passam em container headless, mas não há câmera física disponível nessa validação. Nenhum restart de serviço ou sessão gráfica real foi executado. A contagem de `DmaBuf` identifica somente o tipo fornecido; modifier, fences, import para Vulkan/EGL e apresentação GPU seguem pendentes. Não declarar GPU/zero-copy ou captura ativa em compositor Linux com base no build/headless tests.
- A auditoria do app Tauri é estática. Ela mostra caminhos e contratos existentes, não confirma qual hardware ou backend ficou ativo em uma chamada.
- O workspace Cargo inicial existe; os nomes de crates nativos na arquitetura ainda são ilustrativos e podem ser consolidados.
- A suíte passa no Mac e os probes Linux foram compilados/executados em container Linux arm64 headless. Esse container não prova sessão gráfica, GPU física, driver, codecs, dispositivos ou streams. A validação manual em hardware Linux/Windows real ainda depende desses hosts; Windows também não tem adapter.

## Riscos técnicos

### Compatibilidade de buffers e GPU

IOSurface, DXGI Shared Resources e DMA-BUF diferem em formatos, ownership, sincronização, modifier, fences e identidade do device. Manter um handle não prova zero-copy. Pode haver blit GPU ou readback CPU invisível ao usuário; cada transição precisa de telemetria. O contrato comum exige wrappers `Send + Sync`; cada adapter ainda precisa provar retenção correta e encaminhar operações thread-affine, especialmente durante troca/remoção da GPU.

### Diferenças de runtime Linux

Wayland e X11, GNOME/KDE/wlroots, XDG Portal, PipeWire/session manager, PulseAudio compatibility, ALSA, drivers e pacotes variam. Os probes detectam parte desses serviços e inventariam dispositivos. O adapter abre uma sessão Portal, recebe o FD remoto, negocia formatos raw PipeWire e conta buffers; ainda não valida o picker em uma sessão gráfica, identifica os tipos de memória, importa DMA-BUF, captura X11 diretamente nem reage a hotplug real. DMA-BUF e codecs dependem da negociação real de formato, modifier, dispositivo e sincronização. A matriz completa de desktops/GPUs será progressiva e não pode ser provada no Mac.

### Diferenças de APIs e hardware Windows

Media Foundation, WGC, WASAPI, D3D e codecs disponíveis variam por versão, device, driver, perfil e políticas do sistema. A escolha de D3D11 como base inicial é uma hipótese de cobertura/compatibilidade; D3D12 somente entra quando uma necessidade medida justificar o custo. Builds cruzadas não confirmam picker, permissões ou device real.

### Áudio realtime

CoreAudio, WASAPI e stacks Linux têm clocks, formato, buffering e mecanismos diferentes. AEC depende de áudio de referência alinhado; escolha de biblioteca/processamento de ruído e qualidade percebida requer teste real. Alocação ou bloqueio no callback pode causar glitch mesmo que testes unitários passem.

### Transporte e interoperabilidade

O signaling e os formatos Teams observados no app são privados e não equivalem a Graph Calls público. Construir um motor nativo local não assegura compatibilidade RTC/Teams. O adaptador de transporte, licenças, codecs e procedimentos autorizados de interop precisam de decisão e prova posteriores. Não reimplementar criptografia ou protocolos do zero como atalho.

### Integração futura de renderer

Uma janela própria do lab permite validar captura e composição da engine sem provar integração de uma surface nativa aos tiles da UI Tauri. Z-order, clipping, scroll, resize, fullscreen, HiDPI, múltiplos monitores, eventos de input e ciclo de vida do WebView são riscos separados da engine e pertencem à fase de integração posterior.

## Riscos de projeto

- “Rust-first” não significa que todas as APIs do SO tenham binding Rust oficial ou que seja viável evitar FFI. O core deve ser Rust; adapters podem usar bindings seguros ou FFI encapsulada, auditada e testada.
- Uma camada comum excessiva pode esconder capacidades específicas. O contrato deve ter extensões por backend sem reduzir tudo ao menor denominador comum.
- Manter muitas crates pequenas antes de haver fronteiras estáveis adiciona custo. O layout proposto é conceitual; simplificar módulo/crate é permitido.
- A pasta local antiga `rusty-teams-main/` tem dependências ignoradas pelo Git segundo a auditoria. A engine não deve depender dela; qualquer reutilização futura exige primeiro resolver distribuição, licença, versão e reprodutibilidade.
- GPU-first pode elevar energia ou latência em resoluções pequenas e em sistemas sem import compartilhado. Seleção deve poder escolher CPU/SIMD e sempre mostrar o motivo.

## Como reduzir os riscos

1. Validar uma fatia vertical mínima no Mac antes de expandir todos os subsistemas.
2. Fixar resultado e ambiente de cada POC, sem transformar documentação de API em alegação de runtime.
3. Manter contratos e mocks para desenvolver Linux/Windows sem hardware presente, deixando resultados manuais pendentes de forma visível.
4. Medir transferências, energia, CPU/GPU, latência e estabilidade com um harness reproduzível.
5. Adiar a integração app/Teams até os gates standalone e interop definidos no roadmap.
