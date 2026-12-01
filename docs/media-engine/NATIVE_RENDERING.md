# Renderização e buffers de vídeo nativos

## Meta

O `media-engine-lab` renderiza vídeo em surface nativa sem WebView. No futuro, a aplicação pode incorporar o compositor à área de reunião; essa integração não é parte do primeiro milestone da engine.

## Princípios de frame

- O tipo de frame carrega formato, planos/stride, timestamp monotônico, colorimetria, bit depth, device e storage owner.
- Storage nativo retém o recurso original por referência segura: CVPixelBuffer/IOSurface, textura D3D, DMA-BUF importado ou buffer CPU pool.
- Ownership deve cobrir callback de captura, fila, encoder, compositor, fence e liberação. Handles crus sem lifetime/fence são proibidos no contrato público.
- Fila de vídeo é limitada e pode descartar frames velhos para manter latência; áudio não pode ser bloqueado por composição.
- O core fornece uma fila fixa `VideoFrameQueue`: inserir mantém o frame mais recente e devolve o recurso substituído ao adapter. A captura macOS encaminha sua liberação para um canal limitado atendido pela thread de controle, fora do callback; saturação do canal é contada e pode liberar um recurso no callback como último fallback. A inserção não bloqueia à espera do consumidor, embora produtores concorrentes possam repetir operações atômicas sob contenção. O adapter acompanha descartes e não deixa o consumidor reter buffers sem limite.
- Buffers CPU existem como fallback explícito, nunca como formato obrigatório comum a todos os backends.

## GPU-first sem alegações vagas de zero-copy

### Estado validado no macOS

`MacMetalFrameImporter` importa `CVPixelBuffer` de AVFoundation em texturas `MTLTexture` por plano via `CVMetalTextureCache`. O smoke test executado neste Mac importou 68 frames NV12 1920×1080, cada um com dois planos. O wrapper mantém retido o `CVMetalTexture` junto ao frame. Isso valida criação e lifetime das texturas nesse dispositivo; ainda não há command buffer, shader, blit, composição ou preview, e não é uma medição nem prova de zero-copy.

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

| Plataforma | Preview standalone planejado | Recurso a preservar |
|---|---|---|
| macOS | View/layer Metal em janela do `media-engine-lab`; VideoToolbox e compositor importam CVPixelBuffer via CVMetalTextureCache quando compatível. | IOSurface/CVPixelBuffer, colorimetria e sincronização. |
| Windows | Swap chain/surface D3D11 na janela do laboratório; testar MF hardware MFT e compartilhamento DXGI. D3D12 só se demonstrado vantajoso. | ID3D11Texture2D, keyed mutex/fence quando requerido, device LUID e lifecycle da swap chain. |
| Linux | Surface Vulkan em janela X11/Wayland do laboratório; importar DMA-BUF por external memory/EGL quando modifer/device/sync forem compatíveis. | File descriptors duplicados com ownership, planos, DRM modifier, fence e device matching. |

Estas são direções técnicas. Escolha de crate/binding e modelo de janela precisa de POC em Mac e testes de contrato para Linux/Windows.

## Compositor

O compositor recebe layout/visibilidade como metadados: retângulos em coordenada lógica, escala DPI, crop/fit, ordem de camadas, espelhamento, borda/arredondamento e estado de tile. Ele compõe vídeo/compartilhamento no GPU e desenha labels/controles simples apenas se isso evitar cópia; UI rica permanece responsabilidade de um host futuro.

O primeiro host não é Tauri. O laboratório precisa testar criar/destruir surface, resize, mudança de display, HiDPI, background/oclusão e fullscreen sem a árvore DOM.

## Integração futura com Tauri

Tauri expõe handles nativos (`NSView`/`NSWindow`, `HWND`, `gtk_window`), mas obter um handle não resolve a composição entre surface irmã e WebView. O adapter futuro deverá comparar:

1. **Child view por tile:** overlays DOM podem ficar difíceis por z-order, clipping e scroll.
2. **Compositor nativo agregado sob controles:** reduz número de superfícies; requer sincronizar layout/hit testing.
3. **Textura compartilhada com WebView:** ajuda layout CSS, mas exige caminho de import no compositor do WebView e comprovação de cópias.

Cada opção deve ser testada por OS com popovers/modais sobre vídeo, border radius, scroll, fullscreen, múltiplos monitores, escala fracionária e destruição/recriação. Não transportar frames por `invoke`, evento Tauri, URI fetch, canvas ou WebGL.

## Renderização remota e sincronização A/V

Recepção entrega frames decodificados ao compositor com timestamps correlacionáveis com áudio. O compositor descarta frames atrasados, mantém último frame quando conveniente, respeita timing de apresentação e não espera o WebView. Um teste sintético deve poder variar FPS, tamanho, formato, atraso e frame loss sem RTC/Teams.
