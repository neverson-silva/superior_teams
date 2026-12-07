# Conversation View: auditoria e validação

## Referências examinadas

- `crates/app-desktop/src/features/chat/ChatScreen.tsx`: estrutura do cabeçalho, tabs, ações, barra fixada e composição de mensagens.
- `crates/app-desktop/src/features/chat/chat-ui-styles.ts`: classes compartilhadas Tailwind para layout, mensagens, ações e composer.
- `crates/app-desktop/src/features/chat/ConversationAvatar.tsx` e `crates/app-desktop/src/components/Avatar.tsx`: apresentação, fallback e presença dos avatares.
- `crates/app-desktop/src/features/chat/PinnedMessageBar.tsx` e `message-layout-policy.ts`: barra fixada e regras de agrupamento de mensagens.
- `crates/app-desktop/src/styles.css`: `@theme inline`, tokens de fonte, dimensões e espaçamentos. Não há um arquivo Tailwind config separado no checkout; as extensões usadas aqui estão em `@theme inline`.

## Valores extraídos da implementação React

- Fonte da conversa: `-apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, "Apple Color Emoji", "Segoe UI Emoji", sans-serif`; corpo 14/20px, peso 400, tracking 0.
- Remetente: 12/16px, peso 400; metadados: 11/16px, peso 400.
- Cabeçalho: altura 60px; avatar de conversa selecionada **30×30px** porque `ChatScreen` passa `size="md"`, mapeado por `ConversationAvatar` para o token `chat`. O avatar vazio é um placeholder separado de 36px. Avatares são `rounded-full`; presença, quando aplicável, usa badge de 10px.
- Nome: 16/20px, semibold, truncado e limitado a 320px; tabs 12px medium; gap horizontal 8px, elevando a 12px a partir de 580px; padding lateral 12px/16px; indicador ativo com 3px.
- Botões de ação: 32×32px; glifos de 17px; grupos com gap de 2px. Ações são condicionais por largura e estado.
- Barra fixada: região separada depois do cabeçalho, altura 40px.
- Mensagens: avatar de participante 30px, gutter 9px, rail máximo 66rem (1056px), coluna de mensagem até `min(84%, 800px)`, raio 6px, padding horizontal 15px e vertical 6px/8px, intervalo de grupos 12px.
- Ícones React: `@fluentui/react-icons` 2.0.347. A fonte Fluent resizable usada pelos componentes foi copiada para QML, preservando a licença MIT já incluída na pasta de assets.

O CSS declara uma cadeia de fallback, mas não fixa a fonte efetiva por sistema. Não foi possível extrair o nome da fonte rasterizada efetivamente pelo WebView nem seus estilos computados via DevTools; por isso, a equivalência de métricas do Qt/macOS não está certificada.

## Alterações em `superior_qt`

- `ui/qml/Main.qml`: altura compartilhada dos cabeçalhos, avatar selecionado circular de 30px, composição do nome/tabs/ações, indicadores, Fluent glyphs, barra fixada independente e geometria/padding das mensagens. O texto de mensagem passou a usar line-height fixo de 20px (antes a unidade estava incorreta para `Text.FixedHeight`). Largura máxima de mensagens e fonte/line-height de remetente e metadados agora seguem os tokens identificados. Mensagens próprias usam um spacer anterior à coluna e alinhamento final do balão; mensagens recebidas mantêm o alinhamento inicial.
- `ui/qml/Theme.qml`: centraliza a família de fonte do sistema, tamanhos/line-heights e métricas do Conversation View. Os cinco tipos de tema existentes continuam consumindo os tokens sem alterar seus valores de cor.
- `ui/qml/chat/FluentGlyph.qml` e `ui/qml/assets/fluent/FluentSystemIcons-Resizable.ttf`: renderização dos glifos a partir da fonte Fluent do projeto original.
- `ui/qml/calendar/CalendarPage.qml`: correção de erros de sintaxe QML que impediam o carregamento de `Main.qml` durante a inspeção visual.

Os divisores de ChatList e Conversation Header usam a mesma fronteira estrutural no layout Qt. Os filtros da ChatList ficam abaixo desse divisor; a barra fixada fica abaixo do divisor do Conversation Header e fora do cálculo de seus 60px.

## Evidência e validação

As capturas recortadas estão em `docs/visual-evidence/`:

- `conversation-before.png`: estado Qt antes da correção, com conteúdo do título deslocado para baixo.
- `conversation-qt-after.png`: estado final capturado via Orca; avatar circular de 30px, título, tabs, ações e divisor no cabeçalho.
- `messages-qt-after-right-alignment.png`: conversa capturada após corrigir o alinhamento dos balões enviados para a direita.
- `conversation-tauri-reference.png`: referência Tauri em execução.
- `conversation-actions-menu.png`: menu do cabeçalho aberto via Orca.

O menu abriu com os itens de conversa e fechou com Escape. A captura de referência Tauri foi feita em 1512×882 pontos; Qt, em 1440×882 pontos. Portanto, essas imagens demonstram a correção estrutural e permitem inspeção, mas não são um pixel diff válido em igualdade de dimensões. Na captura do grupo, Tauri mostra fotos reais; o fixture Qt atual só fornece iniciais, então não há paridade de fotografia/fallback demonstrável.

`cargo run` iniciou a aplicação e carregou a tela Chat após o estado inicial; a captura Orca confirmou visualmente os balões enviados encostados à direita da faixa de mensagens. `cargo test` passou, mas descobriu **zero testes**. Durante a execução, `CalendarPage.qml` continua emitindo erros de runtime preexistentes (`model`, `index`, `hour` indefinidos e `Invalid Date`), que não foram resolvidos nesta migração de conversa.

## Pendências que impedem declarar paridade

- Os modelos Qt são fixtures e não reproduzem a mesma conversa, membros, fotos, presença ou estados carregados na instância Tauri.
- A área de mensagens continua reduzida comparada aos componentes React: não foram migrados e verificados todos os tipos de conteúdo, agrupamento, estados de entrega, reações completas, menus contextuais, edição/exclusão/resposta, anexos e comportamento de scroll.
- Só foi exercitado o menu do cabeçalho e seu fechamento; não houve teste de comportamento para todos os controles e estados listados no pedido.
- Não houve captura das duas aplicações no mesmo tamanho nem comparação de bounding boxes/pixel diff por componente. Também não foi validada a fonte rasterizada efetiva do WebView versus Qt em Retina.
- O grupo Qt ainda usa iniciais quando o fixture não fornece fotos. Indicadores de presença, popovers de avatar e todos os estados hover/focus não foram comparados.
- Blur nativo e transparência atrás da janela não foram comparados em macOS, Windows e Linux.

Assim, as correções descritas são implementadas e verificadas em execução, mas este documento não afirma que toda a migração ou os critérios de aceite estejam concluídos.
