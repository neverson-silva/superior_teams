# Limitações e riscos conhecidos

**Status:** limitações da implementação incremental standalone. O Mac já valida câmera→Metal→janela nativa; o pipeline de mídia local completo ainda não está implementado.

## Limites de evidência

- O workspace, core de políticas, inventários Metal/AVFoundation/CoreAudio no Mac e contrato comum de frame existem. A captura por `unique_id` AVFoundation foi validada com frame real; IDs obsoletos falham explicitamente sem selecionar outra câmera. A desconexão física de câmera durante sessão ainda não foi exercitada nem possui recuperação validada. A captura AVFoundation alimenta `VideoFrameQueue` com `CVPixelBuffer` nativo. A execução física mais recente do `camera-capture --metal-process` processou 47 frames NV12 1920×1080 por importação e compute Metal até saídas BGRA privadas. O teste físico opt-in submeteu três frames simultâneos, confirmou a recusa do quarto e aposentou os command buffers. `MacMetalVideoSubmission` mantém os planos importados até a conclusão; ao ser descartada antes disso, espera o command buffer para liberar o lease com segurança. O limite é por quantidade de frames, não por bytes totais de VRAM.

  O comando `camera-preview` apresenta frames NV12 diretamente num drawable `CAMetalLayer` da janela AppKit do lab. Em uma execução de 10 segundos no Mac: 273 callbacks, 271 apresentações concluídas, zero frames rejeitados/descartados e zero backpressure. Isto valida o caminho neste dispositivo, mas não é benchmark nem prova de zero-copy do driver. Resize/fit está implementado, porém HiDPI e troca de monitor ainda não foram exercitados manualmente. `request_camera_access` pede autorização ao macOS de forma não bloqueante quando o estado é indeterminado; neste Mac o estado já era `authorized`, então o SO não exibiu novo diálogo. O fluxo de primeiro diálogo/negação ainda precisa ser testado em instalação sem decisão prévia.

  Captura de microfone por HAL Output Audio Unit está implementada com formato F32 intercalado, pool pré-alocado, fila limitada, métricas de falha/backpressure e checagem TCC sem pedido de permissão. O teste físico no Mac passou: 187 blocos em 2 s, 48 kHz mono, zero falhas de renderização e stop limpo. ScreenCaptureKit tem inventário, captura explícita de display e retenção de `CVPixelBuffer`. O teste físico externo `test/macos/screen_capture_metal_pipeline.rs`, ignorado por padrão, passou neste Mac com a autorização já concedida. Em 2 s, 56 frames NV12 1512×982 foram importados e processados em Metal para texturas BGRA privadas, sem readback, backpressure ou erros; 3 callbacks não completos foram separados corretamente e não contaram como rejeição. O comando não usa picker, não captura janela e não inclui áudio de sistema. Os frames agora leem matriz, primárias e função de transferência dos attachments Core Video; full/limited vem do fourcc do pixel buffer. O conversor Metal usa matrix/range reconhecidos e reporta por contagem quando aplica fallback BT.709/limited. Tone mapping HDR ainda não está implementado, e PQ/HLG não tornam essa saída SDR fiel. `metal-self-test` usa compute sintético e readback shared de 8 bytes para validar preto/branco; não é benchmark. `MacVideoEncoder` cria sessões VideoToolbox H.264/HEVC, solicita política de aceleração, consulta a propriedade de uso real e limita a memória de saída por quantidade e tamanho de access unit. `MacVideoDecoder` reconstrói format description dos parameter sets, usa samples CoreMedia e publica frames decodificados em `CVPixelBuffer` nativo numa fila limitada. O teste opt-in câmera→encode→decode passou neste Mac: 1 frame H.264 e 1 frame HEVC Main foram codificados e decodificados; a execução mais recente copiou 619 bytes no H.264 e 25.764 bytes no HEVC, confirmou aceleração de hardware em ambos, importou as superfícies decodificadas em Metal e não teve erros de callback. O decoder aceita AVC/HEVC com samples length-prefixed, processa cada packet de forma síncrona e copia payload Rust para CoreMedia; não mede desempenho, não oferece zero-copy para o bitstream, renegociação dinâmica nem playback contínuo; cada codec só foi verificado em um frame neste Mac e o teste Metal só confirma importação das texturas, não renderização completa. A sessão/packet queue e a fila de frames têm limites, mas ainda faltam medidas de latência, CPU, energia e estabilidade em chamadas longas. A câmera Linux V4L2 usa MMAP single-planar e copia para armazenamento CPU; captura física, multi-planar e DMA-BUF importado ainda não foram validados. O inventário Vulkan registra versões e extensões anunciadas, sem testar importação DMA-BUF/modifiers. Não há benchmarks nem medidas confiáveis de latência/consumo/qualidade.
- Linux tem um adapter Portal → PipeWire para abrir o picker e receber buffers durante um intervalo limitado; ele observa dimensões/formato/tamanho do payload e conta o tipo SPA de cada bloco recebido, sem pedir mmap, acessar pixels ou reter buffers. Uma interrupção depois do stream ativo inicia uma única sessão Portal nova e pode mostrar o picker novamente; erros de negociação inicial não são repetidos. Também existe captura de câmera V4L2 single-planar MMAP; testes de formato/erro passam em container headless, mas não há câmera física disponível nessa validação. Nenhum restart de serviço ou sessão gráfica real foi executado. A contagem de `DmaBuf` identifica somente o tipo fornecido; modifier, fences, import para Vulkan/EGL e apresentação GPU seguem pendentes. Não declarar GPU/zero-copy ou captura ativa em compositor Linux com base no build/headless tests.
- A auditoria do app Tauri é estática. Ela mostra caminhos e contratos existentes, não confirma qual hardware ou backend ficou ativo em uma chamada.
- O workspace Cargo inicial existe; os nomes de crates nativos na arquitetura ainda são ilustrativos e podem ser consolidados.
- A suíte `cargo test --workspace --all-targets` passou no Mac com 120 testes, nenhum falhou e 9 ficaram ignorados; testes Linux nessa execução foram modelos/contratos, não validação do runtime Linux. Os probes Linux foram compilados/executados anteriormente em container Linux arm64 headless; esse resultado histórico não é foco nem evidência de validação nesta etapa. Esse container não prova sessão gráfica, GPU física, driver, codecs, dispositivos ou streams. A validação manual em hardware Linux/Windows real ainda depende desses hosts; Windows também não tem adapter.

## Riscos técnicos

### Compatibilidade de buffers e GPU

IOSurface, DXGI Shared Resources e DMA-BUF diferem em formatos, ownership, sincronização, modifier, fences e identidade do device. Manter um handle não prova zero-copy. Pode haver blit GPU ou readback CPU invisível ao usuário; cada transição precisa de telemetria. O contrato comum exige wrappers `Send + Sync`; cada adapter ainda precisa provar retenção correta e encaminhar operações thread-affine, especialmente durante troca/remoção da GPU.

### Diferenças de runtime Linux

Wayland e X11, GNOME/KDE/wlroots, XDG Portal, PipeWire/session manager, PulseAudio compatibility, ALSA, drivers e pacotes variam. Os probes detectam parte desses serviços e inventariam dispositivos. O adapter abre uma sessão Portal, recebe o FD remoto, negocia formatos raw PipeWire e conta buffers; ainda não valida o picker em uma sessão gráfica, identifica os tipos de memória, importa DMA-BUF, captura X11 diretamente nem reage a hotplug real. DMA-BUF e codecs dependem da negociação real de formato, modifier, dispositivo e sincronização. A matriz completa de desktops/GPUs será progressiva e não pode ser provada no Mac.

### Diferenças de APIs e hardware Windows

Media Foundation, WGC, WASAPI, D3D e codecs disponíveis variam por versão, device, driver, perfil e políticas do sistema. A escolha de D3D11 como base inicial é uma hipótese de cobertura/compatibilidade; D3D12 somente entra quando uma necessidade medida justificar o custo. Builds cruzadas não confirmam picker, permissões ou device real.

### Áudio realtime

O adapter macOS usa CoreAudio HAL para captura de entrada e saída. A captura física entregou 187 blocos em 2 s sem falhas. O sink de saída aceita buffers F32 intercalados pré-alocados por fila limitada; seu teste físico submeteu somente silêncio por 400 ms e confirmou callbacks, underruns silenciados e stop idempotente. O comando manual `audio-playback` gera um tom audível de diagnóstico, mas não foi executado durante esta validação. Ainda não há medidas de latência, glitches, CPU ou consumo. Não existe loopback de áudio do sistema, AEC, conversão de taxa/canais, hotplug nem playout contínuo conectado ao decoder; AEC depende de referência de reprodução alinhada e qualidade percebida requer teste real. Linux/Windows continuam sem alteração nesta fase.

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
