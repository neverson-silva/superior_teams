# Renderização e buffers de vídeo nativos

## Meta

O `media-engine-lab` renderiza vídeo em surface nativa sem WebView. No macOS, `camera-preview` abre uma janela AppKit do laboratório e apresenta a câmera diretamente em `CAMetalLayer`. A integração dessa surface à área de reunião da aplicação é uma fase posterior.

## Princípios de frame

- O tipo de frame carrega formato, planos/stride, timestamp monotônico, colorimetria, bit depth, device e storage owner.
- Storage nativo retém o recurso original por referência segura: CVPixelBuffer/IOSurface, textura D3D, DMA-BUF importado ou buffer CPU pool.
- Ownership deve cobrir callback de captura, fila, encoder, compositor, fence e liberação. Handles crus sem lifetime/fence são proibidos no contrato público.
- Fila de vídeo é limitada e pode descartar frames velhos para manter latência; áudio não pode ser bloqueado por composição.
- O core fornece uma fila fixa `VideoFrameQueue`: inserir mantém o frame mais recente e devolve o recurso substituído ao adapter. A captura macOS encaminha sua liberação para um canal limitado atendido pela thread de controle, fora do callback; saturação do canal é contada e pode liberar um recurso no callback como último fallback. A inserção não bloqueia à espera do consumidor, embora produtores concorrentes possam repetir operações atômicas sob contenção. O adapter acompanha descartes e não deixa o consumidor reter buffers sem limite.
- Buffers CPU existem como fallback explícito, nunca como formato obrigatório comum a todos os backends.

## GPU-first sem alegações vagas de zero-copy

### Estado validado no macOS

`MacMetalFrameImporter` importa `CVPixelBuffer` em texturas `MTLTexture` via `CVMetalTextureCache` e reconhece NV12, P010 e YUYV (`yuvs` como GBGR422). A [documentação Metal de GBGR422](https://developer.apple.com/documentation/metal/mtlpixelformat/gbgr422) especifica bytes Y0/Cb/Y1/Cr e leitura shader como (Cr, Y, Cb, 1), sem conversão implícita para RGB. O smoke test executado neste Mac importou 68 frames NV12 1920×1080, cada um com dois planos. A captura física AVFoundation entregou `yuvs` como `PixelFormat::Yuyv` em `CVPixelBuffer` 640×480 e restaurou o modo ativo anterior; `tests/macos/yuyv_core_video_import.rs` confirma classificação, stride, ownership, importação GBGR422, conversão sintética limitada para BGRA8 e composição sintética de duas tiles. O teste físico C920 capturou dois frames YUYV, importou ambos como GBGR422 e compôs as tiles em textura BGRA8 privada. O caminho de uma tile foi medido em três execuções release de 10 s; consulte `BENCHMARKS.md` e os relatórios JSON para p95, FPS e CPU. `tests/macos/p010_core_video_import.rs` alocou fixtures P010 full/limited por CoreVideo/IOSurface, importou os planos R16/RG16 e executou compute Metal. O wrapper mantém retido o `CVMetalTexture` junto ao frame. Esses resultados validam criação e lifetime das texturas neste dispositivo, mas não provam ausência de cópias nem desempenho sustentado; o teste `tests/macos/p010_videotoolbox_roundtrip.rs` validou output P010 produzido pelo decoder VideoToolbox neste Mac. Uma câmera que entregue P010, ausência de cópias internas do driver e desempenho sustentado continuam sem comprovação.

### Auditoria de cópias no macOS (2026-12-03)

O adapter consulta `CVPixelBufferGetIOSurface` ao envolver cada frame e guarda o resultado no wrapper nativo. `MacMetalFrameImporter` e `MacVideoEncoder::encode` recusam buffers sem backing IOSurface, sem converter silenciosamente para um buffer CPU. A API Apple define o resultado como o IOSurface que faz backing do pixel buffer; sua presença comprova storage compartilhável, mas não garante que AVFoundation, VideoToolbox, Metal ou o driver não façam transferências internas. O `CVMetalTextureCache` cria uma textura a partir do image buffer existente, e a importação mantém `CVMetalTexture`/`CVPixelBuffer` vivos durante o uso GPU ([`CVPixelBufferGetIOSurface`](https://developer.apple.com/documentation/corevideo/cvpixelbuffergetiosurface%28_%3A%29), [`CVMetalTextureCacheCreateTextureFromImage`](https://developer.apple.com/documentation/corevideo/cvmetaltexturecachecreate%28_%3A_%3A_%3A_%3A_%3A%29)).

| Trecho do caminho | Operação que o código do app executa | Classificação honesta |
|---|---|---|
| AVFoundation → `VideoFrame` | Retém `CVPixelBuffer`; lê formato, planos, colorimetria e timestamp; não mapeia os planos de pixels. | Sem cópia CPU de pixels escrita pelo adapter. Cópias internas do AVFoundation não são observáveis aqui. |
| `CVPixelBuffer` → Metal | Importa planos via `CVMetalTextureCache`; exige IOSurface; retém a texture bridge e o frame original. | Importação/alias GPU; sem cópia de pixels escrita pelo adapter. Transferências internas continuam não comprovadas. |
| Câmera → VideoToolbox | Passa o mesmo `CVPixelBuffer` para `VTCompressionSessionEncodeFrame`; exige IOSurface e confere aceleração quando a política pede hardware. | Sem cópia de pixels escrita pelo adapter. H.264 e HEVC físicos usaram encoder/decoder com `Some(true)` neste M4; isso não demonstra ausência de cópias internas do VideoToolbox. |
| Câmera → preview/composição | Compute lê os planos importados e escreve no drawable ou na surface de saída. | Trabalho e escrita na GPU; não é zero-copy literal porque converte/formata pixels. O preview escreve direto no drawable, sem textura BGRA intermediária ou readback. |
| Metal processado → VideoToolbox | Reutiliza IOSurface do pool de saída do encoder e grava o resultado do compute nesse novo buffer. | GPU transform/conversão para uma nova surface; sem readback CPU, mas não é zero-copy. |
| VideoToolbox → packet → decoder | Retém `CMSampleBuffer`, referencia segmentos do `CMBlockBuffer`; o decoder os anexa com `kCFAllocatorNull` enquanto o packet fica emprestado no decode síncrono. | Sem flatten/cópia de payload pelo adapter. SPS/PPS/VPS são copiados uma vez como configuração de controle; `EncodedVideoPacket::into_data()` copia apenas se o consumidor pedir dados contíguos. |
| Metal readback e `into_data()` | Só existem em métodos diagnósticos ou chamadas explícitas do consumidor. | Cópias intencionais fora do caminho padrão; testes sintéticos leem poucos bytes para asserções. |

A prova sintética negativa também confirmou que buffers apoiados por bytes CPU externos são recusados pelo import Metal e pelo encoder antes do processamento. Câmera AVFoundation e display ScreenCaptureKit passaram pela importação Metal após o gate IOSurface. A prova física da câmera completou 24 frames H.264 e 24 HEVC, com aceleração de encoder/decoder confirmada, zero drops/erros e zero bytes copiados nos counters de payload do adapter ([evidência](evidence/macos/iosurface-zero-copy-gate/2026-12-03/run-01.json)). Ela valida apenas as fronteiras controladas pelo Rust. O objetivo global de “100% zero-copy” permanece **não comprovado** enquanto não houver prova de transferências internas por profiling/driver e enquanto Linux ainda materializa frames CPU e Windows não tiver esse pipeline validado.

`MacMetalVideoProcessor` compila compute shaders para NV12→BGRA, P010→BGRA8 e YUYV→BGRA8, e codifica dispatches assíncronos em command buffers Metal. O shader GBGR422 seleciona luma por pixel e chroma compartilhado pelo par, aplica matriz/range e grava direto na saída BGRA. Para P010, normaliza os códigos de 10 bits armazenados nos bits altos das palavras de 16 bits e aceita range full/limited. A API de conversão genérica preserva a transferência de entrada; para P010 com attachments explícitos BT.2020 + PQ/HLG, `submit_imported_p010_to_sdr_bgra_with_colorimetry` lineariza no Metal, converte primaries BT.2020→BT.709, aplica shoulder para branco de referência SDR e codifica sRGB. O teste externo `tests/macos/color_metadata.rs` validou attachments e amostras sintéticas no M4; fonte física PQ/HLG e display HDR seguem pendentes. `MacMetalVideoSubmission` mantém os planos Core Video importados vivos até a conclusão e limita a três as saídas simultâneas; quando o limite está cheio, retorna backpressure em vez de reter frames sem limite. A conversão aceita matrizes BT.601/709/2020. O adapter lê matrix, primárias e função de transferência dos attachments Core Video; o fourcc define o range. A escolha efetiva e cada fallback explícito BT.709/limited são reportados. A textura BGRA de saída usa storage privado por padrão para permanecer na GPU.

O `media-engine-lab camera-capture --metal-process` percorre câmera AVFoundation → `CVPixelBuffer` → `CVMetalTextureCache` → compute Metal NV12→BGRA em textura privada. Uma execução real no Mac processou 47 frames 1920×1080, sem descartes ou backpressure.

O comando `media-engine-lab camera-preview` anexa `CAMetalLayer` à view AppKit da janela nativa do laboratório e converte os planos NV12 diretamente para o drawable Metal. Não cria uma textura BGRA intermediária nem faz readback CPU; resize preserva a proporção e usa barras pretas por compute GPU. A execução real por 10 segundos neste Mac recebeu 273 callbacks AVFoundation, apresentou e concluiu 271 frames 1920×1080, sem rejeições, descartes ou backpressure. Isso valida captura→import→compute→present neste dispositivo, não é benchmark nem prova de ausência de cópia interna do driver. O teste externo `tests/macos/camera_metal_pipeline.rs` também exercita três submissões simultâneas e recusa do quarto frame. `metal-self-test` e `tests/macos/metal_compute.rs` verificam NV12 sintético; `tests/macos/p010_metal_compute.rs` verifica P010 sintético em range full/limited; e `tests/macos/p010_core_video_import.rs` valida a alocação CoreVideo/IOSurface e importação Metal dos planos P010 sintéticos. Os testes de compute leem de volta apenas 8 bytes para diagnóstico. O teste `tests/macos/p010_videotoolbox_roundtrip.rs` também provou que o decoder VideoToolbox fornece P010 no perfil HEVC Main10 testado neste Mac. Ainda não há fonte física de câmera P010/HDR. Metadata PQ/HLG e tone mapping sintético estão testados pelo caminho acima; o decoder VideoToolbox já produziu P010 para o teste HEVC Main10. ScreenCaptureKit também foi exercitado: 56 frames NV12 1512×982 em 2 s importados e processados por compute até texturas BGRA privadas, sem readback ou backpressure. `tests/macos/screen_capture_metal_pipeline.rs` mantém essa integração opt-in fora da suíte padrão. O teste opt-in do `SCContentSharingPicker` selecionou a janela host (NV12 560×152) e o display inteiro (NV12 1512×982, display_id 1), com primeiro frame e encerramento limpo em ambos. O adapter também abre o modo de seleção de aplicativo e tem um teste opt-in que valida o tipo de alvo; o teste físico também selecionou `Code` (`com.microsoft.VSCode`); o filtro ScreenCaptureKit veio como estilo `Display` com um único app incluído, foi classificado como `Application`, entregou um frame NV12 3024×1964 e encerrou ([evidência](evidence/macos/screen-picker-application/2026-12-02/run-03.json)). Um benchmark headless release repetido três vezes no Apple M4 com webcam C920 mediu cerca de 24 FPS, zero drops e p95 GPU entre 0,606 e 0,870 ms; a amostra caracteriza apenas câmera→import→compute, sem apresentação. A baseline e medições abrangentes ainda precisam de outros formatos/resoluções, capture→present, energia, Instruments e soak. O lifecycle visual foi validado com resize, fullscreen, minimização/restauração, HiDPI Retina 2×, oclusão e soak de 15 min ([evidência](evidence/macos/preview-window-lifecycle/2026-12-02/run-01.json)). Troca/hotplug de monitor, fonte HDR física e apresentação em display HDR permanecem pendentes. Captura de janela e áudio do sistema foram exercitados com sucesso neste Mac.

Classificar operações por trecho:

| Classe | Definição |
|---|---|
| No CPU copy | A referência ao mesmo storage é retida; sem copiar bytes de pixels para RAM. |
| GPU import | Handle externo importado para outra API GPU; pode haver mapeamento/alias sem cópia de pixel, mas exige sincronização. |
| GPU blit | Cópia/conversão executada em GPU; não é zero-copy, mas não é readback CPU. |
| CPU copy | Bytes de imagem copiados/conversão executada na CPU. |
| CPU readback | Pixels saem do domínio GPU para RAM. Contabilizar e evitar no caminho padrão. |

O relatório deve dizer contagens e resolução/tamanho aproximados por classe. Convert color space, crop, resize e efeitos podem exigir GPU work/blit mesmo quando o storage é compartilhado. Nenhuma POC deve chamar o pipeline de zero-copy sem provar a ausência de readbacks/copies relevantes.

O adapter Linux Portal/PipeWire reporta o tipo SPA real de cada bloco de dados (`MemPtr`, `MemFd`, `DmaBuf`, `MemId` ou desconhecido), baseado nos buffers entregues. A captura diagnóstica não solicita `MAP_BUFFERS`, não acessa os pixels e devolve os buffers ao PipeWire. Um bloco `DmaBuf` observado ainda não prova importação, sincronização ou apresentação Vulkan/EGL.

A câmera V4L2 Linux usa quatro buffers MMAP single-planar; o slice de cada buffer é emprestado pelo driver até o próximo dequeue. Para atender o ownership de `VideoFrame`, o adapter copia formatos raw NV12/P010/YUYV/GREY para armazenamento CPU limitado e contabiliza os bytes copiados. Isso fornece fallback e exercita o stream real, mas não satisfaz o caminho GPU-first; importação DMA-BUF, sincronização, formatos multi-planar e surface Vulkan/EGL permanecem pendentes.

## Superfícies por plataforma

| Plataforma | Preview standalone | Recurso a preservar |
|---|---|---|
| macOS | `camera-preview` usa uma view AppKit criada pelo laboratório e `CAMetalLayer`; compute NV12→BGRA escreve diretamente no drawable. Execução real validada por 10 segundos neste Mac. | IOSurface/CVPixelBuffer, colorimetria e sincronização. |
| Windows | Swap chain/surface D3D11 na janela do laboratório; testar MF hardware MFT e compartilhamento DXGI. D3D12 só se demonstrado vantajoso. | ID3D11Texture2D, keyed mutex/fence quando requerido, device LUID e lifecycle da swap chain. |
| Linux | Surface Vulkan em janela X11/Wayland do laboratório; importar DMA-BUF por external memory/EGL quando modifer/device/sync forem compatíveis. | File descriptors duplicados com ownership, planos, DRM modifier, fence e device matching. |

Estas são direções técnicas. Escolha de crate/binding e modelo de janela precisa de POC em Mac e testes de contrato para Linux/Windows.

## Compositor

O compositor recebe layout/visibilidade como metadados: retângulos em coordenada lógica, escala DPI, crop/fit, ordem de camadas, espelhamento, borda/arredondamento e estado de tile. Ele compõe vídeo/compartilhamento no GPU e desenha labels/controles simples apenas se isso evitar cópia; UI rica permanece responsabilidade de um host futuro.

**Estado no macOS:** `MacMetalVideoProcessor::submit_video_composition` compõe até nove fontes NV12/P010/YUYV numa textura BGRA privada limitada. Cada fonte é convertida diretamente para seu retângulo físico por compute, sem texturas intermediárias ou blits; os frames de origem ficam retidos até a GPU terminar. `tests/macos/metal_compositor.rs` valida tiles NV12, `tests/macos/p010_metal_compositor.rs` valida tiles P010 sintéticos e pixels descobertos, e `tests/macos/yuyv_core_video_import.rs` valida tiles YUYV sintéticas. `tests/macos/mixed_format_metal_composition.rs` importa fixtures CoreVideo NV12, P010 e YUYV simultaneamente e submete as três tiles numa saída privada BGRA de 6×2; a execução headless usou quatro dispatches compute, sem blits ou readback. Integrações físicas compuseram dois CVPixelBuffers NV12 e dois YUYV numa saída privada 640×360, com três dispatches compute e zero blits/readbacks. A composição YUYV foi repetida em três execuções release, cada uma com 5 warmups e 100 amostras; cada operação consumiu dois frames AVFoundation novos, com sequência e timestamp crescentes, sem drops ou rejeições. O p95 GPU ficou entre 0,094 e 0,1127 ms. Isso mede composição contínua de frames de uma câmera, mas não sincronização de câmeras independentes, layouts de reunião, superfície de janela, HiDPI, apresentação ou energia.

O primeiro host não é Tauri. O laboratório precisa testar criar/destruir surface, resize, mudança de display, HiDPI, background/oclusão e fullscreen sem a árvore DOM.

## Integração futura com Tauri

Tauri expõe handles nativos (`NSView`/`NSWindow`, `HWND`, `gtk_window`), mas obter um handle não resolve a composição entre surface irmã e WebView. O adapter futuro deverá comparar:

1. **Child view por tile:** overlays DOM podem ficar difíceis por z-order, clipping e scroll.
2. **Compositor nativo agregado sob controles:** reduz número de superfícies; requer sincronizar layout/hit testing.
3. **Textura compartilhada com WebView:** ajuda layout CSS, mas exige caminho de import no compositor do WebView e comprovação de cópias.

Cada opção deve ser testada por OS com popovers/modais sobre vídeo, border radius, scroll, fullscreen, múltiplos monitores, escala fracionária e destruição/recriação. Não transportar frames por `invoke`, evento Tauri, URI fetch, canvas ou WebGL.

## Renderização remota e sincronização A/V

Recepção entrega frames decodificados ao compositor com timestamps correlacionáveis com áudio. O compositor descarta frames atrasados, mantém último frame quando conveniente, respeita timing de apresentação e não espera o WebView. Um teste sintético deve poder variar FPS, tamanho, formato, atraso e frame loss sem RTC/Teams.
