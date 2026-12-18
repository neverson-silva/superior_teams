# Investigação dos indicadores de Presence

## Diagnóstico

O badge compartilhado é desenhado em `src/ui/chat/presence_badge.rs`. A conversa o chamava diretamente com 12 logical pixels em `message_timeline.rs`; a mesma máscara Fluent de 16 × 16 era reduzida para caber nesse badge. A lista de chats já usava 10 logical pixels. O overlay fica no canto inferior direito do avatar com offsets de −1 logical pixel.

As máscaras são SVGs monocromáticos do pacote `@fluentui/react-icons@2.0.347`; `tinted_mask` as entrega ao `gpui::svg` e aplica a cor com `text_color`. As máscaras têm `viewBox` de 10 × 10 ou 16 × 16 conforme o estado. Não há PNG intermediário, gradiente, tint adicional nem opacity no componente. Os tokens dark anteriores tinham alpha 1.0, e `Theme::color_rgb` lê os canais RGB do catálogo sem aplicar transparência. A aparência desbotada vinha da paleta RGB escolhida no catálogo, não de uma mistura de cores no badge.

O screenshot macOS é gravado com o perfil Display do monitor. A conversão do perfil para sRGB mostrou os valores RGB aplicados no SVG; sem essa conversão, os valores do PNG bruto pareciam diferentes. A captura de comparação e os crops estão em `docs/visual-validation/presence-badges/`.

## Alterações

- Adicionada `PresenceBadgeVariant` para `ChatMessage`, `ChatList`, `ChatHeader`, `UserProfile` e `TopBar`, além dos contextos existentes de menu, rail, perfil e participante de reunião.
- `ChatMessage` usa 10 logical pixels externos e o asset Fluent de 10 px renderizado a 8 logical pixels. O pixel de cada lado do contorno usa a cor da superfície da mensagem. O avatar de 30 logical pixels e o offset de overlay permaneceram iguais.
- Os outros contextos mantiveram seus tamanhos existentes; as cores semânticas compartilhadas foram atualizadas apenas no tema dark.
- A comparação fornecida indica `#63B543`, `#BE463D` e `#DDA72B`. Na captura real do Teams instalado, `Available` mediu `#3EB838` e `Busy` mediu `#D13538` depois da conversão do perfil Display para sRGB. A implementação usa esses valores observados para os estados visíveis; o bundle oficial aplica o mesmo token vermelho a Busy e DoNotDisturb. `Away` mantém `#DDA72B`, da comparação fornecida, porque nenhum avatar Away estava visível na captura live. Todos os tokens têm alpha 1.0.
- `Offline` e `Unknown` mantêm o token neutro existente (`#77777D`). O estado Out of Office mantém o token existente porque a comparação enviada não fornece uma amostra numérica para ele; o bundle instalado aponta para `colorPaletteBerryForeground3`, mas a captura não permite resolver esse token em um hex equivalente confiável.
- O normalizador de estados continua refletindo os nomes do Teams: `BeRightBack`, `AvailableIdle` e `BusyIdle` aparecem como ausente; `Busy` continua ocupado. O serializer de atualizações realtime continua ativo e agora testa a distinção entre `Busy` e `BusyIdle`.

## Comparação no macOS

A captura foi feita em escala 1× no mesmo tema dark, com Teams oficial em uma mensagem aberta e o preview GPUI isolado usando o componente de produção. O conteúdo da foto do avatar oficial foi mascarado no crop; os pixels do indicador e de sua borda foram mantidos. O avatar do preview usa o avatar de 30 px e `ChatMessage`.

- [Comparação lado a lado em 1×](visual-validation/presence-badges/presence-comparison-1x.png): Teams oficial à esquerda; GPUI à direita. Os dois crops têm 32 × 32 px e não foram ampliados.
- [Preview GPUI completo em 1×](visual-validation/presence-badges/render-quality-preview-1x.png).
- [Crop do avatar do Teams](visual-validation/presence-badges/teams-chat-message-avatar-1x.png) e [crop do Superior Teams](visual-validation/presence-badges/superior-chat-message-avatar-1x.png).

O badge de mensagem mede 10 logical pixels no código e os SVGs dependem do atlas vetorial do GPUI para rasterizar segundo a escala física da janela. O preview registrou `Window::scale_factor() = 1.00`. Não havia monitor Retina ou com escala diferente de 1× disponível nesta sessão; os fatores 1,25×–3× não foram verificados visualmente. Windows e Linux também não foram executados nesta validação.

## Validação

- `cargo check --manifest-path crates/desktop/Cargo.toml --example render_quality_preview` passou.
- `cargo check --manifest-path crates/desktop/Cargo.toml --bin superior-teams-desktop` passou no macOS.
- `cargo test --manifest-path crates/desktop/Cargo.toml --bin superior-teams-desktop presence -- --nocapture` passou: 16 testes de paleta, dimensões, estados, payload realtime, cache/deltas de Presence e projeção da chatlist.
- `cargo test --manifest-path crates/desktop/Cargo.toml --example render_quality_preview -- --nocapture` passou: 10 testes, incluindo dimensões por variante, nomes e normalização de estados, tokens de cor e SVGs monocromáticos.
- Um teste em `avatars.rs` valida que o payload enviado à UI mantém os metadados do snapshot e normaliza `Busy` e `BusyIdle` corretamente.
- `git diff --check` passou.

