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

`MacMetalFrameImporter` importa `CVPixelBuffer` de AVFoundation em texturas `MTLTexture` por plano via `CVMetalTextureCache`. O smoke test executado neste Mac importou 68 frames NV12 1920×1080, cada um com dois planos. O wrapper mantém retido o `CVMetalTexture` junto ao frame. Isso valida criação e lifetime das texturas nesse dispositivo, mas não prova ausência de cópias nem desempenho.

`MacMetalVideoProcessor` compila um compute shader NV12→BGRA e codifica dispatches assíncronos em command buffers Metal. `MacMetalVideoSubmission` mantém os planos Core Video importados vivos até a conclusão e limita a três as saídas simultâneas; quando o limite está cheio, retorna backpressure em vez de reter frames sem limite. A conversão aceita matrizes BT.601/709/2020 e range full/limited. O adapter lê matrix, primárias e função de transferência dos attachments Core Video; o fourcc define o range. A escolha efetiva e cada fallback explícito BT.709/limited são reportados. A textura BGRA de saída usa storage privado por padrão para permanecer na GPU.

O `media-engine-lab camera-capture --metal-process` percorre câmera AVFoundation → `CVPixelBuffer` → `CVMetalTextureCache` → compute Metal NV12→BGRA em textura privada. Uma execução real no Mac processou 47 frames 1920×1080, sem descartes ou backpressure.

O comando `media-engine-lab camera-preview` anexa `CAMetalLayer` à view AppKit da janela nativa do laboratório e converte os planos NV12 diretamente para o drawable Metal. Não cria uma textura BGRA intermediária nem faz readback CPU; resize preserva a proporção e usa barras pretas por compute GPU. A execução real por 10 segundos neste Mac recebeu 273 callbacks AVFoundation, apresentou e concluiu 271 frames 1920×1080, sem rejeições, descartes ou backpressure. Isso valida captura→import→compute→present neste dispositivo, não é benchmark nem prova de ausência de cópia interna do driver. O teste externo `tests/macos/camera_metal_pipeline.rs` também exercita três submissões simultâneas e recusa do quarto frame. `metal-self-test` e `tests/macos/metal_compute.rs` verificam pixels sintéticos, com readback diagnóstico de 8 bytes. ScreenCaptureKit também foi exercitado: 56 frames NV12 1512×982 em 2 s importados e processados por compute até texturas BGRA privadas, sem readback ou backpressure. `tests/macos/screen_capture_metal_pipeline.rs` mantém essa integração opt-in fora da suíte padrão. O `SCContentSharingPicker` está ligado ao fluxo `screen-capture --pick`; falta executar a validação interativa de seleção e primeiro frame. Tone mapping HDR, HiDPI, troca de monitor, oclusão prolongada e performance medida também continuam pendentes. Captura de janela e áudio do sistema foram exercitados com sucesso neste Mac.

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

**Estado no macOS:** a primeira fatia GPU do compositor está implementada em `MacMetalVideoProcessor::submit_nv12_composition`. Ela limpa uma textura BGRA privada limitada e converte cada fonte NV12 diretamente para o retângulo físico de destino, sem texturas intermediárias ou blits; a lista é limitada a nove fontes e os frames de origem ficam retidos até a GPU terminar. O teste sintético verifica tiles, aspecto e pixels descobertos; o teste físico compôs dois CVPixelBuffers NV12 da câmera numa saída privada 640×360, com três dispatches compute e zero blits/readbacks. Isso valida o núcleo de composição, não simultaneidade de câmeras, layouts de reunião, superfície de janela, HiDPI ou desempenho.

O primeiro host não é Tauri. O laboratório precisa testar criar/destruir surface, resize, mudança de display, HiDPI, background/oclusão e fullscreen sem a árvore DOM.

## Integração futura com Tauri

Tauri expõe handles nativos (`NSView`/`NSWindow`, `HWND`, `gtk_window`), mas obter um handle não resolve a composição entre surface irmã e WebView. O adapter futuro deverá comparar:

1. **Child view por tile:** overlays DOM podem ficar difíceis por z-order, clipping e scroll.
2. **Compositor nativo agregado sob controles:** reduz número de superfícies; requer sincronizar layout/hit testing.
3. **Textura compartilhada com WebView:** ajuda layout CSS, mas exige caminho de import no compositor do WebView e comprovação de cópias.

Cada opção deve ser testada por OS com popovers/modais sobre vídeo, border radius, scroll, fullscreen, múltiplos monitores, escala fracionária e destruição/recriação. Não transportar frames por `invoke`, evento Tauri, URI fetch, canvas ou WebGL.

## Renderização remota e sincronização A/V

Recepção entrega frames decodificados ao compositor com timestamps correlacionáveis com áudio. O compositor descarta frames atrasados, mantém último frame quando conveniente, respeita timing de apresentação e não espera o WebView. Um teste sintético deve poder variar FPS, tamanho, formato, atraso e frame loss sem RTC/Teams.
