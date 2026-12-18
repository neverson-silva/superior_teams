# Auditoria estática de paridade do calendário Qt → GPUI

Data: 2026-12-10  
Escopo: calendário, reuniões e popovers do crate `desktop`.

## Resultado e limite da validação

Foi feita uma comparação estática dos componentes QML de calendário com suas views GPUI, dos pontos de entrada de ações e do encaminhamento ao backend Rust. Foram corrigidos tokens estruturais, distribuição das semanas mensais e detalhes de densidade visual em cards e diálogos.

O build do binário GPUI terminou com sucesso. Isso comprova compilação, mas **não comprova paridade completa**: a aplicação não foi aberta, não foram capturados screenshots das versões Qt/GPUI e não foram executadas interações com uma conta ou fixture. Essa limitação respeita a instrução anterior de não abrir o app nem usar acessibilidade. Os screenshots fornecidos nesta conversa são referências/diagramas de diferenças, não capturas comparáveis de uma sessão executada.

Consequentemente, os critérios de paridade em runtime, responsividade, estados de rede, fluxos de reunião e métricas de desempenho continuam pendentes de validação visual/funcional. O relatório distingue abaixo o que foi verificado no código do que ainda não foi provado.

## Arquivos auditados

| Qt/QML | GPUI/Rust correspondente | Área |
|---|---|---|
| `crates/superior_qt/ui/qml/calendar/CalendarPage.qml` | `src/ui/calendar/calendar_page.rs` | Toolbar, mês, semana/dia, sidebar, overflow, eventos, navegação |
| `crates/superior_qt/ui/qml/calendar/CalendarEventDialog.qml` | `src/ui/calendar/calendar_event_dialog.rs` | Detalhes, participantes, respostas, ações |
| `crates/superior_qt/ui/qml/calendar/CalendarEventContextMenu.qml` | `src/ui/calendar/calendar_event_context_menu.rs` | Menu, submenus, exclusão e ações |
| `crates/superior_qt/ui/qml/calendar/QuickMeetingDialog.qml` | `src/ui/calendar/quick_meeting_dialog.rs` | Reunir agora e link |
| `crates/superior_qt/ui/qml/calendar/ScheduleMeetingDialog.qml` | `src/ui/calendar/schedule_meeting_dialog.rs` | Agendamento, convidados e disponibilidade |
| `crates/superior_qt/ui/qml/calendar/CalendarActivityDialog.qml` | `src/ui/calendar/calendar_activity_dialog.rs` | Transcrições e presença |
| `crates/superior_qt/ui/qml/Theme.qml` | `assets/theme-colors.json`, `src/ui/theme.rs` | Tokens e variantes de tema |
| `crates/superior_qt/ui/qml/AppWindow.qml` | shell compartilhado em `src/ui/app/` | Title bar e App Rail |

Também foram rastreados os dispatchers de UI em `src/ui/app/root/calendar_handlers.rs` e `src/ui/app/root/dispatch.rs`, e os adaptadores em `src/app_backend_parts/backend_calendar.rs`.

## Matriz de equivalência

| Componente | Referência Qt e propriedades observadas | Implementação GPUI | Divergência/correção | Evidência e limite |
|---|---|---|---|---|
| Toolbar e área estrutural | `CalendarPage.qml`: toolbar de 58 px, separador de 1 px, área sem espaçamento externo; grupo de navegação 133×34 px e seletor de visualização de 32 px | `calendar_page.rs` | Introduzidos tokens de chrome/canvas próprios do calendário; a view usa o canvas como fundo e removeu o wrapper/padding externo da grade | Leitura de QML/Rust e build. Alturas aparentes dependem do layout em execução e não foram comparadas por screenshot |
| Cores estruturais | Tema Qt e cores fornecidas pelo usuário: chrome `#242324`, canvas/células `#1F1F1F`; título/App Rail `#302E30` | `assets/theme-colors.json`, lidos por `calendar_page.rs` | `calendarChromeBackground` e `calendarCanvasBackground` aplicados em todos os temas; no escuro, valores `#242324` e `#1F1F1F`. As cores dos eventos existentes foram preservadas | JSON parseado; verificadas as seis variantes de tema. App Rail e title bar não foram alterados nesta mudança porque os valores indicados já coincidiam |
| Mês: linhas e colunas | `CalendarPage.qml`: GridLayout com sete colunas, linhas preenchendo a altura, `rowSpacing: 0`, células com clipping e capacidade calculada a partir da altura efetiva | `calendar_page.rs::month_grid` | Linhas e colunas GPUI usam `flex_grow(1)`, `flex_basis(0)` e mínimo zero; conteúdo deixa de definir a altura de uma semana. Célula clipa eventos e apresenta overflow `+N` | Estrutura estática confirma distribuição igual. A altura usada para calcular quantos eventos cabem é uma estimativa derivada de `window.bounds()`, subtraindo 152 px; mês de 4/5/6 linhas e overflow ainda precisam de screenshot real |
| Mês: cards e indicadores | QML: card de 32 px, raio 4, espaçamento vertical 2 px, padding horizontal 8 px, horário/título 12 px; stripe lateral de 4 px, padrão para tentative/out-of-office | `calendar_page.rs::event_chip` e `calendar_event_stripe` | Densidade de 2 px, card mensal 32 px, padding horizontal 8 px e stripe sólida/padronizada alinhados ao código de referência | Comparação estática de dimensões e regras. Elipse, antialiasing, truncamento e comportamento do hover não foram comparados em runtime |
| Semana/dia: grade temporal | QML: 24 horas × 96 px; 48 slots de 48 px; coluna horária de 56 px; área all-day separada e scroll abaixo dela | `calendar_page.rs::day_column`, `all_day_column`, render principal | GPUI mantém os mesmos valores-base e separa header/faixa all-day da área vertical com scroll; posiciona eventos por minuto e duração | Valores e código comparados. Não houve captura executada, teste de scroll, timezone, sobreposição ou redimensionamento |
| Semana/dia: eventos simultâneos | `CalendarPage.qml::timedPlacementsForDate`: ordena por início/fim/id, agrupa intervalos sobrepostos, aloca lanes e largura | `calendar_page.rs::day_column` | Algoritmo GPUI segue a mesma ordenação, agrupamento, reutilização de lane e `lane_count` | Equivalência estática de algoritmo. Resultados visuais com eventos reais simultâneos não foram medidos |
| Mini calendário | QML: dias de 25 px, raio 13, coluna com 2 px, linha com 4 px; seleção circular; títulos de 13/9/10 px | `calendar_page.rs::mini_calendar` | Dias GPUI usam caixa 25×25 com `rounded_full`, colunas/linhas com os espaçamentos correspondentes e sincronização pela data selecionada | Leitura do código. Não foi testado clique/navegação junto da grade principal |
| Agenda do dia e próximos eventos | QML: sidebar fixa de 260 px; margens 14 px; separação vertical 12 px; agenda vazia de 96 px; cards de agenda de 82 px/spacing 8; próximos de 32 px/spacing 5 | `calendar_page.rs` sidebar e helpers `sidebar_agenda_card`/`sidebar_upcoming_row` | Sidebar GPUI fixa em 260 px, padding 13 px, gap 12 px; mini dias circulares e títulos de seção com tracking 1 px | Código comparado. Quebras responsivas/scroll e arredondamento de métricas de fonte dependem de captura em execução |
| Popover de evento | `CalendarEventDialog.qml`: largura 400/560 px conforme estado, clamp ao host, barra superior 4 px, margens/linhas explicitamente definidas, ações de reunião antes dos detalhes | `calendar_event_dialog.rs` | Composição GPUI passou a usar margem zero no container e seções com espaçamentos/margens do QML; barra de acento atravessa o topo; ícones e separadores adicionados; controles e caixa de comentário usam surface1 | Comparação estática do layout. Animação GPUI permanece somente em opacity; QML também anima scale. Não afirmo paridade dessa animação |
| Menu de contexto e overflow | `CalendarEventContextMenu.qml` e `CalendarPage.qml`: menu/submenus ancorados e limitados à janela, ações contextualizadas | `calendar_event_context_menu.rs`, `calendar_page.rs::overflow_popup` | Foram mantidas ações tipadas e encaminhadas ao mesmo handler; popup GPUI aplica clamp e fecha com Escape/clique externo conforme código | Fluxos inspecionados estaticamente. Posicionamento nas bordas da janela requer execução para ser comprovado |
| Reunir agora | `QuickMeetingDialog.qml`: 600 px máx. com margens do host, fundo `#292929`, borda `#414141`, campo `#292929`, controle de borda `#686868`, linha/link, botão de cópia e ações de 32 px; inicia e fecha antes de emitir pedido | `quick_meeting_dialog.rs` | Adicionados tokens semânticos para fundo/bordas; cabeçalho, botão copiar e ação para criar seguem dimensões/pesos do QML; início fecha o diálogo antes do dispatch | Código e caminho de dispatch comparados. GPUI usa elipse ao final; QML usa `ElideMiddle` para URL, diferença residual |
| Nova reunião e disponibilidade | `ScheduleMeetingDialog.qml`: modal 470 px, campos/labels de 10–12 px, participantes e pedido de disponibilidade por intervalo | `schedule_meeting_dialog.rs`, dispatch e backend calendar | Corrigidas as métricas de rótulos auxiliares e conversão de horários RFC3339 para hora local, mantendo fallback para data sem offset | Código estático. Não foi validado contra payload real de timezone, disponibilidade, criação/edição ou erros do servidor |
| Transcrição/presença | `CalendarActivityDialog.qml`: lista com altura de 80–300 px, texto de transcrição 280 px, estados vazios e navegação de retorno | `calendar_activity_dialog.rs` | Estrutura GPUI apresenta as mesmas listas/estados vazios; o campo `loading` não adiciona indicador visual extra | Código comparado. Não houve carregamento real de transcrição ou relatório |
| Backend e sincronização | QML emite `actionRequested`, `availabilityRequested`, `meetingScheduled` e `eventJoinRequested`; `AppWindow.qml` conecta a `AppBackend` | `calendar_handlers.rs`, `dispatch.rs`, `backend_calendar.rs` | Mantidas as intenções GPUI e chamadas existentes para carregar range, participantes, atividade, disponibilidade, reuniões, respostas, exclusão, join e refresh. Nenhuma regra de negócio de calendário foi reimplementada em `Render` | Rotas estáticas verificadas. Sem chamadas reais autenticadas, não há prova funcional ponta a ponta |

## Alterações desta rodada

- `assets/theme-colors.json`: tokens semânticos de chrome/canvas do calendário e de superfícies/bordas do diálogo Reunir agora, com variantes para escuro, claro, clássico e alto contraste.
- `src/ui/calendar/calendar_page.rs`: calendário sem o wrapper externo, linhas mensais com crescimento uniforme, clipping/overflow de eventos e ajustes de densidade para cards/sidebar/mini calendário.
- `src/ui/calendar/calendar_event_dialog.rs`: estrutura interna do popover, cabeçalho, ações, detalhes, participantes, respostas e superfícies de entrada.
- `src/ui/calendar/quick_meeting_dialog.rs`: tokens, hierarquia e dimensões do diálogo Reunir agora; fechamento antes do pedido de início.
- `src/ui/calendar/schedule_meeting_dialog.rs`: hierarquia tipográfica dos rótulos e conversão de horários RFC3339 para local.
- `src/ui/chat/sidebar_label.rs` e visibilidade do módulo: reutilização do helper de tipografia com tracking para cabeçalhos compartilhados.

Não foram alterados arquivos em `better-teams/` nem `rusty-teams-main/`. Nenhum arquivo de backend de calendário foi editado nesta rodada. O checkout contém outras alterações pendentes fora deste escopo, preservadas.

## Fluxo de backend rastreado

O fluxo GPUI encontrado é: interação de calendário → `CalendarIntent`/ação de diálogo → `calendar_handlers.rs` ou `dispatch.rs` → métodos já existentes de `AppBackend` → `backend_calendar.rs` → atualização do estado GPUI. Foram localizados os caminhos para carregar intervalo/categorias, participantes, atividade de reunião, disponibilidade, criação/edição, exclusão, resposta ao convite, join e refresh. A auditoria confirmou o encaminhamento no código, não a resposta real de um tenant.

## Verificações executadas

- `cargo build --locked --bin superior-teams-desktop`: **passou** no crate desktop.
- `cargo test --locked --bin superior-teams-desktop calendar`: **não chegou a executar testes**; a compilação do target de teste falhou porque `src/infrastructure/remote/teams/mod.rs:138` declara um módulo cujo arquivo `src/infrastructure/remote/teams/../../../../tests/unit/startup_data.rs` não existe. Esse módulo fica fora do escopo do calendário e não foi criado/alterado nesta rodada.
- `git diff --check`: **passou**.
- `rustfmt --edition 2024 --check` nos arquivos Rust do escopo: **passou**.
- Parse de `assets/theme-colors.json`: **passou**.
- Não foi aberta nenhuma janela nem usada ferramenta de acessibilidade.
- Não foram capturados screenshots de runtime, executados testes de interação ou coletadas métricas de CPU/memória/latência. Portanto não há comparação de pixels nem afirmação de ausência de regressão de performance. A tentativa de teste automatizado também ficou bloqueada pelo módulo ausente acima.

O build reportou avisos preexistentes de APIs depreciadas/não usadas e o aviso de incompatibilidade futura para `block v0.1.6`; não houve erro de compilação.

## Pendências comprovadas

1. Capturar Qt e GPUI na mesma resolução, DPR, tema, data e conjunto de eventos para mês, semana, dia, popover e diálogo de nova reunião.
2. Validar em runtime os meses com quatro, cinco e seis semanas e a estimativa de capacidade visual mensal (`window.bounds() - 152 px`).
3. Validar lanes de eventos simultâneos, all-day, eventos que cruzam meia-noite, fuso horário e scroll temporal com dados equivalentes.
4. Comparar ações reais de participantes, disponibilidade, criação/edição, exclusão, resposta, join, transcrição e presença em sessão autenticada/fixture.
5. Avaliar a animação de escala do popover e o truncamento central do URL em Reunir agora; o código GPUI atual não é idêntico nesses pontos.
6. Medir layout em mais de uma dimensão de janela e coletar métricas de performance antes/depois, que não podem ser inferidas do build.

Até executar essas validações, a formulação correta é **paridade estática parcial implementada; paridade visual e funcional completa ainda não comprovada**.
