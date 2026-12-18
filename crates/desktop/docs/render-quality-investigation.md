# Investigação de qualidade de renderização

## Resultado

A causa foi o caminho de rasterização por `Image` usado para ícones que já eram SVGs. A correção encaminha os ícones Fluent e as máscaras de presença ao elemento vetorial `gpui::svg`, que rasteriza a partir dos limites físicos já ajustados ao monitor e os guarda no atlas vetorial monocromático do GPUI. As dimensões lógicas, os desenhos, o posicionamento e a paleta foram mantidos.

## Causa comprovada

Antes, `fluent_icon` entregava o caminho `.svg` a `img(...)` ([implementação anterior](../src/ui/assets.rs), função `fluent_icon`). No GPUI 0.3.0, um SVG recebido pelo cache de imagens era convertido em `RenderImage` por `render_single_frame(bytes, 1.0)` (`gpui/src/elements/img.rs`). O renderizador aplica `SMOOTH_SVG_SCALE_FACTOR = 2` ao SVG e registra a imagem com fator 2 (`gpui/src/svg_renderer.rs`). Por exemplo, um Fluent de origem 20 × 20 virava um bitmap RGBA fixo de 40 × 40; o elemento continuava sendo desenhado entre 13 e 24 logical pixels, qualquer que fosse o fator do monitor.

O desvio era maior nas presenças. A implementação anterior alterava `width` e `height` do SVG para 64, preservava o `viewBox` de 16 × 16 e então criava uma `Image`. O fator 2 do GPUI produzia um bitmap RGBA de 128 × 128 para um badge exibido entre 10 e 16 logical pixels. A cache local também duplicava essa imagem por glifo e cor, até 32 entradas.

O inventário dos 714 SVGs de `assets/fluent` encontrou três viewBoxes: 624 de 20 × 20, 52 de 24 × 24 e 38 de 16 × 16. Nenhum usa atributos `stroke`, `stroke-width`, `stroke-linecap` ou `stroke-linejoin`: os símbolos são paths preenchidos. Um teste verifica em cada arquivo a cor monocromática esperada e que as variantes de tema mapeadas para o mesmo path canônico têm a mesma geometria, ignorando somente a cor.

## Pipeline corrigido

- `fluent_icon`, `tinted_fluent_icon` e os símbolos inline usam `svg()` com `external_path` ou `data`; a cor existente é passada separadamente como `text_color`.
- `presence_badge::tinted_mask` usa a mesma rota vetorial. O círculo verde/vermelho e seu símbolo são um path preenchido do próprio SVG de presença (por exemplo, `PresenceAvailable16Filled-mask.svg`, viewBox 16 × 16). O fundo contrastante e o anel para estados personalizados continuam sendo primitivas arredondadas do GPUI. `Window::paint_quad` ajusta seus limites e bordas à grade física; o shader Metal calcula a borda arredondada por distância assinada com threshold de antialiasing de 0,5 pixel. Não há arredondamento manual de coordenadas lógicas.
- O GPUI ajusta os limites ao fator do monitor antes de pintar SVGs e traços. A chave do atlas inclui o path e o tamanho físico rasterizado; a cor é aplicada ao sprite, portanto vários tons compartilham a mesma máscara.
- O GPUI rasteriza o SVG com `resvg`/`tiny-skia` em um pixmap, extrai a máscara alpha e a armazena no atlas `Monochrome` de um byte por pixel. No Metal, a máscara é amostrada com filtro linear e multiplicada pelo alpha da cor. O renderizador usa rasterização 2× sobre os limites físicos como suavização incorporada ao GPUI.
- Ao mudar o fator de escala, o GPUI invalida entradas SVG antigas do atlas e mantém as imagens polícromas. No macOS, o evento de mudança de tela atualiza o fator da janela. O teste do próprio GPUI cobre a remoção das entradas SVG ao mudar o fator.

Não multiplicamos `px(size)` pelo fator de escala na aplicação. O tamanho pedido segue em logical pixels; o GPUI converte os limites para pixels físicos uma única vez. Um ícone de 16 logical pixels segue esta conta:

| Fator | Área visível física | Máscara GPUI com suavização 2× |
| --- | ---: | ---: |
| 1× | 16 × 16 | 32 × 32 A8 |
| 1,25× | 20 × 20 | 40 × 40 A8 |
| 1,5× | 24 × 24 | 48 × 48 A8 |
| 2× | 32 × 32 | 64 × 64 A8 |
| 3× | 48 × 48 | 96 × 96 A8 |

Os limites são arredondados em pixels físicos, inclusive quando a origem lógica é fracionária; a espessura de traço também usa o ajuste de pixels do GPUI. Não arredondamos coordenadas lógicas do overlay. A variante `ChatMessage` agora usa 10 logical pixels externos e uma máscara Fluent de 8 logical pixels; as demais variantes semânticas preservam as dimensões de seus contextos. O fator interno de suavização 2× vem do GPUI, não foi acrescentado pela aplicação. A investigação específica de Presence está em [presence-badge-investigation.md](presence-badge-investigation.md).

## Cache e memória

O caminho vetorial evita a cache RGBA fixa por cor: o GPUI compartilha máscaras monocromáticas por path e tamanho, e a tintura fica no sprite. Ignorando alinhamento e padding do atlas, uma máscara de presença de 10 logical pixels ocupa 20 × 20, 40 × 40 ou 60 × 60 bytes A8 a 1×, 2× ou 3×. O caminho anterior ocupava 128 × 128 × 4 = 65.536 bytes por glifo/cor. Para um Fluent de 16 logical pixels, o atlas usa 1.024, 4.096 ou 9.216 bytes A8; para 24 logical pixels, 2.304, 9.216 ou 20.736 bytes. Os bitmaps anteriores desses ícones ocupavam 6.400 bytes e 9.216 bytes RGBA, respectivamente. Em 3×, uma máscara suave pode ocupar mais que o bitmap antigo, mas cresce para acompanhar a densidade, é monocromática e compartilhada entre cores. Essa memória acompanha a resolução física e o fator de suavização padrão do GPUI; não há desligamento global de cache nem cache duplicada por cor.

Os logos OneDrive e Viva Engage da rail são uma exceção existente: PNGs 48 × 48 desenhados a 24 logical pixels. Eles não usam o pipeline SVG e foram preservados porque não encontrei um asset vetorial equivalente no conjunto usado por esta UI. Têm resolução de origem suficiente para 2×; 3× e fotos/imagens de perfil não foram reamostradas nem verificadas como ícones vetoriais.

## Capturas e validação

As capturas são PNGs reais do macOS, sem ampliação ou supersampling posterior. O monitor usado é um Dell U3425WE em `3440 × 1440`, com UI reportada em `3440 × 1440`; o Dell P2219H conectado também reporta escala 1×. A janela de preview registrou `Window::scale_factor() = 1.00`.

- Antes: janela do Superior Teams em execução, 1712 × 1116 — [captura](visual-validation/render-quality/before-superior-teams.png).
- Depois: janela GPUI de preview isolado, 986 × 479 — [captura](visual-validation/render-quality/after-native-svg-preview.png). Ela usa diretamente os componentes de ícones, tema e presença da aplicação, nos tamanhos lógicos existentes, sem inicializar o backend de chat.
- Referência: Microsoft Teams oficial em execução no mesmo Mac e monitor, 1717 × 1104 — [captura](visual-validation/render-quality/microsoft-teams-reference.png).

As janelas de antes/depois têm dimensões diferentes; ambas foram capturadas no mesmo monitor 1×. O preview permite observar os glifos Fluent e os badges em tamanhos de avatar pequenos, mas não é uma captura da shell completa depois da mudança.

Validações executadas:

- `cargo check --manifest-path crates/desktop/Cargo.toml --bin superior-teams-desktop` — passou no macOS.
- `cargo check --manifest-path crates/desktop/Cargo.toml --example render_quality_preview` — passou.
- `cargo test --manifest-path crates/desktop/Cargo.toml --example render_quality_preview bundled_fluent_svg_assets_are_monochrome_with_known_tint_colors -- --nocapture` — 1 teste passou para os 714 SVGs.
- O preview foi executado como janela GPUI nativa no macOS e registrado em escala 1×. `rustfmt --check` nos arquivos desta mudança e `git diff --check` passaram.

## Limites da validação

Não havia monitor Retina ou com fator diferente de 1× nesta máquina. A tabela para 1,25×–3× descreve a conversão física e rasterização demonstradas pelo código GPUI, mas esses fatores não foram observados visualmente nesta sessão. Também não movi a janela entre telas com fatores diferentes.

O `cargo test --bin superior-teams-desktop --no-run` não compila o harness geral porque fixtures atuais não inicializam campos obrigatórios de `Conversation`, `GraphMessage` e `RealtimeEventPublisher`; por isso, o teste de assets foi executado pelo harness isolado que inclui os módulos de produção. O teste interno do GPUI para invalidar o atlas ao trocar de escala existe no código-fonte, mas não foi executado: o recurso `test-support` desta cópia do GPUI não compila sem os arquivos de fontes IBM Plex Sans e Lilex.

As verificações cruzadas do binário não chegaram à compilação da UI: Linux parou porque falta `x86_64-linux-gnu-gcc`, exigido pelo build nativo de `ring`; Windows MSVC parou porque o compilador C disponível no macOS não tem os headers de sistema MSVC, começando por `assert.h`. Portanto Windows e Linux não tiveram build ou validação visual nesta máquina. A alteração usa apenas APIs de SVG do GPUI compartilhadas entre plataformas; isso preserva a arquitetura portátil, mas não substitui build nativo e screenshots nessas plataformas.
