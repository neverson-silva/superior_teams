# Auditoria de memória e performance — Superior Teams Qt

**Data:** 8 de dezembro de 2026  
**Escopo auditado:** `/Users/neverson/myspace/superior_teams/superior_qt` (Rust, CXX-Qt, C++ e Qt/QML)  
**Resultado:** auditoria de código e snapshots de execução; sem alterações de produto.

## Escopo e limite da comparação

O usuário esclareceu que **não existe uma versão Rust pura disponível nesta base nem no ambiente desta auditoria**. Não foi inventado nem inferido qualquer detalhe sobre sua implementação. A diferença relatada de aproximadamente 120 MB não pode ser decomposta por comparação direta sem executar os dois binários em condições pareadas. Portanto, **0 MB dessa diferença foi explicado por comparação A/B; os 120 MB permanecem sem atribuição**. A auditoria abaixo identifica custos e riscos concretos dentro do aplicativo Qt, mas não os converte artificialmente em uma explicação para esse delta.

Não foi possível executar um ciclo autenticado/release independente sem reutilizar o Keychain, o banco local e a sessão da instalação ativa. O app disponível estava autenticado e sincronizando em modo de desenvolvimento; não iniciamos uma segunda cópia para evitar concorrência na mesma conta/banco. A auditoria de runtime usa snapshots observacionais dessa instância, além de controles mínimos isolados. Não houve captura QML Profiler válida nem attach de Instruments: o attach de `xctrace` foi recusado pelo ambiente e o app não estava iniciado com a infraestrutura de depuração QML. O resultado não afirma que exista vazamento.

## Método e versões

- `ui/Cargo.toml` fixa `turso = "=0.8.4"` (feature `fts`, sem features padrão); Cargo.lock confirma a resolução.
- `qmake6 -query QT_VERSION` e `pkg-config` identificaram Qt **6.12.0** para Core, Gui, Qml e Quick. `otool -L` do binário release também mostrou os módulos Qt usados em 6.12.0.
- `cargo build --release` concluiu com sucesso; a execução do binário release não foi feita contra o perfil autenticado ativo.
- No app debug durante sincronização/chat, snapshots de `footprint` do processo filho da janela registraram **345–415 MB** de footprint e picos reportados de **434–451 MB**. Os snapshots não são uma baseline idle/release. Em snapshots distintos, Malloc Small ficou perto de 181–182 MB; IOSurface em 62–75 MB; memória gráfica física própria em 51–103 MB; IOAccelerator em ~14 MB em um dos snapshots. Essas categorias variam no tempo e não devem ser somadas a categorias de `vmmap` que representam a mesma memória.
- Controles temporários arm64, compilados com clang++ otimizado e Qt 6.12.0, foram medidos com `footprint` enquanto vivos. Um binário Rust mínimo foi compilado com `rustc -C opt-level=2`. Cada valor abaixo é um único snapshot; não é benchmark estatístico nem substitui o benchmark por etapas pedido.

| Controle isolado | Footprint observado |
|---|---:|
| Rust mínimo com sleep | 1.136 KB |
| `QCoreApplication` | 3.280 KB |
| `QGuiApplication` | ~11 MB |
| `QGuiApplication` + `QQmlEngine` + `QtObject` | ~13 MB |
| `QQmlApplicationEngine` + `Window`/`Rectangle`, `QT_QPA_PLATFORM=offscreen` | 7.681 KB |

O último controle é menor porque usa o plugin offscreen e não mede a janela visível, compositor, superfície de renderização, texturas ou GPU. Os valores não são aditivos: bibliotecas limpas compartilhadas, backend gráfico, plugin de plataforma e momento do snapshot afetam o footprint. Eles estabelecem que o runtime Qt mínimo custa alguns MB nesta configuração, mas **não atribuem o consumo da aplicação completa nem os 120 MB**. O controle por etapas com backend gráfico idêntico e capture repetida permanece pendente.

Ferramentas verificadas/usadas: `footprint`, `vmmap`, `sample`, `otool`, `pgrep`, `cargo build --release`, compiladores C++/Rust e REA static binary inspection. Um attach de `xctrace` falhou por restrição de depuração; `leaks` não forneceu evidência válida de vazamento (processo não debuggable/read-only, poucas alocações). `qmlprofiler` existe, mas não foi possível anexar ao processo já em execução.

## Fluxo de dados observado

O caminho principal de mensagens é: Turso cursor → `Row`/`Message` Rust → cache Rust opcional → JSON serializado em `QString` → parse de JSON no QML → `ListModel` `messages` → delegates da `ListView` → scene graph. Cada etapa é demonstrada por `ui/src/infrastructure/local/turso_adapter.rs:247–261`, `ui/src/infrastructure/remote/teams/serialization.rs:3–38`, `ui/src/app_backend_parts/backend_chats.rs:126–162`, `ui/qml/AppWindow.qml:744–786` e `ui/qml/chat/ChatConversationWindow.qml:209–214`.

Isto comprova representações simultâneas e trabalho de conversão na transferência; não quantifica bytes por camada. Em particular, o cache de mensagens pode manter uma cópia Rust e `get()` retorna `Message::clone()` (`ui/src/application/message_cache.rs:8–20, 65–75, 144–159`). A lista QML também mantém rows materializadas. O caminho não é zero-copy.

## Descobertas

### Problemas comprovados por código

| Problema / severidade | Evidência e causa | Impacto | Correção sugerida / confiança |
|---|---|---|---|
| Calendário mensal cria N×D delegates — **alta** | `ui/qml/calendar/CalendarPage.qml:971–973` cria células do mês com `Repeater`; em cada célula, `:1001–1020` outro `Repeater` usa o modelo completo de eventos. Cada evento vira um Rectangle em cada célula; eventos fora da data recebem `visible=false` e `height=0`, mas continuam sendo objetos QML. `eventPositionOnDate()` percorre o modelo inteiro para cada delegate (`:556–565`). | Para 42 células e 2.000 eventos (limite possível na rota Graph), até 84.000 instâncias de Rectangle/filhos, com verificações lineares repetidas. É um problema estrutural de quantidade de objetos e CPU. A tela é carregada sob demanda, então não custa o tempo todo. Não foi medido em execução. | Projetar os eventos por data antes do delegate e instanciar apenas os eventos efetivamente exibidos por célula; medir QML Profiler e contagem de objetos com 100/500/1.000/10.000 eventos. **Comprovado no código; impacto real provável, não medido.** |
| Histórico QML cresce com todo o trecho percorrido — **alta** | `ui/qml/AppWindow.qml:744–786` faz `JSON.parse` da página e adiciona/atualiza `ListModel`; `:872–902` insere páginas antigas no começo sem remover páginas distantes. Uma página antiga só é buscada após scroll intencional (`:903–920`). A `ListView` reutiliza delegates (`ChatConversationWindow.qml:209–214`), mas isso não limita o número de rows armazenadas no modelo. Ao trocar de chat o modelo é limpo. | Sessão longa em uma conversa pode reter cada mensagem visitada no JS/QML até trocar de conversa ou limpar o estado. Virtualização dos delegates não limita o modelo. Não é carregamento integral do banco na abertura. | Manter janela móvel de mensagens e cursor/página no backend; preservar âncora visual ao descartar páginas fora da janela. Medir memória contra scroll progressivo em banco grande. **Comprovado no código; bytes não medidos.** |
| Buffer de query materializa todos os resultados — **média** | `ui/src/infrastructure/local/turso_adapter.rs:247–261` drena todo cursor em `Vec` antes de devolver iterator. Consultas com `LIMIT` permanecem limitadas; a abstração, porém, elimina streaming e deixa sem proteção consultas que não limitam linhas. | Pico adicional proporcional ao tamanho de cada resultado não paginado e retenção até o iterator terminar. Não representa o banco inteiro em geral. | Adicionar API de visita incremental/consumo em lotes nos hot paths não paginados; manter materialização onde o limite é pequeno e medido. **Comprovado.** |
| Lista de IDs de chat sem limite — **média** | `ui/src/infrastructure/local/database/conversations.rs:70–84` seleciona todos os IDs visíveis e os coleta em `Vec<String>`. O serviço de sincronização depois reduz prioridade/lote, mas já recebeu a lista completa (`chat_sync_service.rs:90–103`). | RAM e custo de query crescem com quantidade de chats, embora só IDs sejam retidos. | Paginar/priorizar no SQL e consumir lote incrementalmente. **Comprovado.** |
| Cache de presença lê mais linhas do que usa — **média** | `ui/src/infrastructure/local/database/presence.rs:19–31` busca todos os snapshots recentes da conta e filtra os `user_ids` desejados em Rust; limpeza de snapshots expirados ocorre apenas em save (`:35–54`). | Materializa snapshots de usuários não solicitados em cada consulta; dimensão depende do número de usuários recentes. | Filtrar IDs no SQL em lotes e manter prazos/índice adequados. **Comprovado.** |
| Atualizações de reunião usam filas sem limite — **média, potencial de pico** | `ui/src/app_backend_parts/backend_calendar.rs:468` cria `unbounded_channel` para comandos; `:502–504` cria outro para `MeetingCallUpdate`. O dispatcher drena updates e agenda um closure no thread Qt (`:507–515`). O publisher de realtime geral usa canal limitado a 256 (`ui/src/infrastructure/remote/teams_realtime.rs:51–66`), mostrando que a reunião tem uma política diferente. | Se callbacks produzirem updates mais rápido do que o thread Qt processa, tanto a fila Tokio quanto closures/payloads enfileirados no Qt podem crescer durante a chamada. Não observamos crescimento nem taxa de produção; não é vazamento confirmado e pode haver baixa frequência normal. | Agrupar/coalescer updates de estado/roster, limitar fila e definir política de descarte/recuperação para cada tipo de evento; medir fila e atraso durante reunião/chamada. **Fila sem limite comprovada; impacto runtime não verificado.** |
| Caminho de mensagens duplica dados em transferência — **média** | Rust serializa estrutura em JSON (`serialization.rs:3–38`), passa string pela bridge (`backend_chats.rs:126–162`); QML analisa e materializa rows (`AppWindow.qml:750–786`). `query_map` já mantém `Vec` Rust. Cache `MessageLru` tem orçamento nominal de 32 MiB (`message_cache.rs:8–20`), porém é estimado, não uma contabilidade do allocator; `get()` clona mensagem (`:144–159`). | Pico temporário de strings/objetos e custo de CPU na conversão; armazenamento persistente adicional no cache e modelo ativo. Não há medida por camada que permita converter isso em MB observados. | Prioridade posterior ao calendário e janela de histórico: bridge/modelo tipado incremental para evitar JSON full-page, depois perfil de alocação A/B. Manter cache caso os hits justifiquem seu custo. **Duplicação estrutural comprovada; economia não quantificada.** |
| Rota de calendário Teams não tem cap local demonstrado — **média** | `ui/src/infrastructure/remote/teams/calendar.rs:55–90` chama `calendarView`, desserializa a resposta `Value` e coleta `value`; nesta rota não foi encontrado loop de paginação/cap do cliente. Fallback Graph é limitado a `$top=100` e até 10 páginas (`:152–194`). | A quantidade real pode ser controlada pelo serviço remoto/payload, mas a aplicação não demonstra limite próprio nessa rota. Snapshots JSON são armazenados e até 8 ranges sobrepostos podem ser lidos/deserializados (`database/calendar.rs:23–55`); até 16 ranges são conservados (`:153–212`), sem teto de bytes. | Aplicar limites/paginação validados para o contrato real e orçamento de bytes/eviction, sem perder eventos necessários. **Ausência de limite cliente comprovada; volume efetivo depende do serviço.** |
| Módulos de WebEngine vinculados e inicializados — **média, causalidade RAM não medida** | `ui/build.rs:11–17` liga `Pdf`, `Multimedia` e `WebEngineQuick` incondicionalmente. `ui/src/main.rs:58–87` sempre chama `initialize_qt_webengine()` antes de instanciar `QGuiApplication` e um `QQmlApplicationEngine`; inicialização C++ chama `WebEngineQuick::initialize()`. `AuthenticationWindow.qml:116–154` carrega `WebEngineView` por Loader somente ao abrir login Microsoft, o que é lazy no nível do componente. | Módulos estão no binário e WebEngine é inicializado mesmo após autenticação. No snapshot de processos não havia `QtWebEngineProcess`; portanto, renderer separado ou parcela grande de RAM não foi comprovada. | Instrumentar baseline release com/sem init e módulos opcionais antes de decidir mover inicialização; validar login e PDF/multimídia. **Link/init comprovados; economia potencial desconhecida.** |

### Caminhos bem limitados ou eficientes observados

- Mensagens não carregam o histórico integral ao abrir conversa: `latest_messages` seleciona colunas explícitas e limita a 100 (`database/messages.rs:393–416`); `messages_before` também limita a 100 (`:444–475`). O modelo de domínio usa projeções, não `SELECT *` nesse caminho. Índices `(chat_id,created_at DESC,id DESC)` existem na inicialização do schema.
- Paginação de conversas é limitada a 1–100 linhas (`database/conversations.rs:1–67`), mas as páginas já visitadas continuam no ListModel de chat até reset. Isso limita cada request, não o crescimento acumulado da sessão.
- A cache de mensagens Rust tem budget nominal de 32 MiB, stats de hits/misses/evictions e política de eviction (`message_cache.rs:8–20, 95–141`). O budget estima conteúdo e overhead; não equivale a RSS/footprint nem inclui modelo QML.
- Mapa de URLs de mídia é limitado a 96 itens (`app_backend.rs:480–481`, `backend_chats.rs:329–338`).
- `ListView` de mensagens usa `reuseItems: true` (`ChatConversationWindow.qml:209–214`), mas não há instrumentação runtime que prove contagem efetiva ou comportamento de delegates em cada cenário.
- `ChatList.qml:263–271` também usa `reuseItems: true` e `cacheBuffer: 480` pixels. O buffer é uma faixa extra para delegates próximos da viewport, não quantidade fixa de itens; sem medida de altura/contagem não há evidência de que o valor esteja excessivo.
- Fallback Graph de calendário é limitado a 10 páginas de 100 eventos, mas a rota Teams principal não apresenta o mesmo limite cliente identificado.

### Separação por subsistema

| Subsistema | Evidência encontrada | Estado |
|---|---|---|
| Turso/SQLite | Turso local 0.8.4, uma conexão encapsulada em `Arc<Mutex<Connection>>` (`database.rs:44–47`); chamada serializada via `spawn_blocking`/mutex (`core.rs:425–438`). `PRAGMA fts_merge_threshold=128` no adapter; `synchronous=NORMAL` e `foreign_keys=ON` no bootstrap (`core.rs:29–30`). Consultas de mensagens projetadas/paginadas. | Não há pool de conexões nem carregamento total de mensagens demonstrado. FTS e operações usam o mesmo caminho serializado; impacto precisa de perfil. Não aplicar PRAGMAs de SQLite tradicional sem confirmar suporte na versão Turso fixada. |
| Rust e bridge | Tokio multi-thread; uma `QQmlApplicationEngine`; valores passam por serialização JSON/QString em vários modelos. Há caches com limites em alguns domínios, mas sem telemetria de footprint/alocações do processo por subsistema. | Duplicação de mensagens comprovada por fluxo; sem atribuição em bytes. Runtime/thread count variou durante o watcher e sincronização; snapshot de threads não é baseline estável. |
| C++ / Qt | Binário release liga Qt Core/Gui/Qml/Quick/QuickControls2/Pdf/Multimedia/WebEngineQuick em 6.12.0. Um engine é instanciado em `main.rs`. | Nenhuma evidência de múltiplos `QQmlEngine`. Módulos desnecessários potencialmente carregados, mas memória marginal não medida isoladamente além dos controles mínimos. |
| QML / delegates | Mensagens usam `ListView`; calendário mensal usa `Repeater` aninhado por evento×dia. Chat/conversation models acumulam páginas visitadas. | Virtualização de mensagens não comprovadamente defeituosa; modelo QML continua sem limite temporal. Calendário é o maior risco estrutural identificado. |
| Imagens / GPU | `footprint` viu IOSurface e categorias gráficas relevantes durante execução; mapa URL de mídia tem cap de 96. Fotos de perfil são persistidas em tabela e buscadas sob demanda. | Não houve contagem de `QImage/QPixmap`, textura, resolução, cache, eviction ou IOSurface por imagem. Atribuição exata da parcela gráfica é desconhecida. |
| Ciclo de vida / vazamentos | Uma instância de engine; componentes de autenticação WebEngine são lazy no QML. `leaks` e attach Instruments não deram evidência válida. | **Nenhum vazamento confirmado.** Pages invisíveis que continuam instanciadas e retenções por callbacks exigem instrumentação e navegação automatizada. |

## Respostas objetivas

1. **Por que há ~120 MB adicionais?** Ainda não é possível concluir: não há binário Rust puro nem execução pareada. Dentro do Qt app há ao menos dois riscos concretos: histórico QML cresce conforme usuário percorre páginas e calendário pode criar milhares de delegates invisíveis; ambos aguardam medição para quantificar sua parcela.
2. **Quanto é Qt?** Controles mínimos observaram ~3 MB em `QCoreApplication`, ~11–13 MB em GUI/QML e ~7,5 MB no controle Quick offscreen. Isso não é custo completo Qt Quick com backend gráfico e não deve ser extrapolado para 120 MB.
3. **Quanto é implementação?** Nenhuma quantidade de MB isolada com validade causal foi medida. Foram comprovadas duplicações/caminhos sem limites descritos acima.
4. **Turso está corretamente utilizado?** Em mensagens, sim quanto a projeção e paginação: colunas explícitas, cursor e página máxima 100. A abstração `query_map` materializa resultados; chats e presença têm consultas sem filtro/limite proporcional ao conjunto.
5. **Dados que deveriam ficar só no banco?** Mensagens antigas do chat ativo são mantidas em `ListModel` conforme o scroll. IDs de todos os chats e presença recente de usuários não solicitados também são materializados em Rust.
6. **Duplicações entre Rust/C++/Qt/QML?** Mensagens passam por `Message`/cache, serialização JSON/QString e parse/materialização QML. Confirmado estruturalmente, bytes desconhecidos.
7. **Virtualização funciona?** `ListView` virtualiza delegates segundo o contrato Qt, mas não foi instrumentada em runtime. Isso não limita o tamanho do modelo. A agenda mensal não é virtualizada por item: `Repeater` aninhado constrói evento×célula.
8. **Componentes invisíveis?** Sim no calendário: delegates fora da data ficam invisíveis/altura zero, mas continuam instanciados. Outros componentes não foram instrumentados.
9. **Caches sem limite?** Cache de mensagens tem budget nominal e URLs de mídia têm cap. Calendário preserva até 16 snapshots sem limite de bytes; resposta Teams não mostrou cap do lado cliente. Não foi identificado um cache RAM global medido.
10. **Vazamentos/retensões?** Nenhum vazamento confirmado. Há retenção intencional/acumulativa do modelo de mensagens enquanto a conversa permanece selecionada.
11. **Multimídia antecipada?** WebEngine é inicializado no startup embora o `WebEngineView` do login seja lazy; módulos Pdf/Multimedia também são ligados. O custo incremental real não foi isolado.
12. **Menor RAM alcançável?** Não pode ser estimado com segurança sem baseline release idle, profiling por componente e benchmark da referência Rust. O controle offscreen não é estimativa de aplicativo.
13. **Maior retorno provável?** Corrigir a construção de eventos no calendário; limitar janela de mensagens; tornar chat IDs/presença filtrados no SQL; medir e só então lazy-load WebEngine/Pdf/Multimedia.
14. **Comprovado vs desconhecido?** Estruturas, queries e duplicações citadas são comprovadas em código. O impacto em MB de cada uma, vazamentos, contagem efetiva de delegates no app, memória GPU detalhada e origem do delta de 120 MB permanecem desconhecidos.

## Plano priorizado de correção e verificação

1. **Calendário (alto impacto potencial, complexidade média, risco médio):** indexar/projetar eventos por dia antes de instanciar UI; não criar Rectangle invisível para cada evento em cada dia. Capturar QML Profiler e contagem por cenários 100/500/1.000/10.000, confirmar custo de bindings e estabilidade visual.
2. **Janela de histórico de mensagens (alto impacto potencial, média/alta complexidade, risco de UX médio):** manter apenas viewport + buffer paginado na `ListModel`, com cursor de histórico e âncora de scroll preservada. Comparar 1k/10k/100k/1M persistidas com a mesma janela visível; registrar modelo, delegates e footprint após estabilização.
3. **SQL de chat/presença (médio impacto, complexidade baixa/média, risco baixo):** paginar/priorizar chat IDs em SQL; filtrar presence IDs no banco em lotes. Medir o tempo total e confirmar que não se troca memória por excesso de round-trips.
4. **Calendário remoto e snapshots (médio impacto, média complexidade):** verificar paginação/cap da rota Teams, limitar bytes dos snapshots e reduzir desserialização de ranges sobrepostos; respeitar os limites do serviço.
5. **Bridge de mensagens (médio impacto, alta complexidade):** instrumentar tamanho/pico das representações; considerar modelo C++/Qt tipado e incremental apenas se o perfil mostrar custo relevante em JSON/QString/QML. Não remover cache sem medir hits e benefício.
6. **Inicialização de módulos Qt (impacto não conhecido, complexidade média, risco funcional médio):** baseline release A/B com/sem WebEngineQuick/Pdf/Multimedia e validação dos fluxos de login, PDF, chamadas e reuniões antes de alterar linkage/init.
7. **Benchmark pareado completo (necessário para responder ao delta; alta coordenação):** obter acesso autorizado ao binário Rust puro, mesma máquina/arquitetura/monitor/conta/dataset e build release; repetir os cenários definidos pelo usuário. Até isso ocorrer, deixar os 120 MB como não explicados.

## Pendências que limitam a conclusão

- Não há binário/código da versão Rust pura; delta não comparável.
- Não há benchmark release autenticado, idle e repetido do Qt app.
- QML Profiler/Allocations/Leaks não puderam anexar a esta execução; falta instrumentação de delegates, modelos, caches e alocação por camada.
- Não foram gerados datasets sintéticos de até 1 milhão de mensagens nem automatizados todos os cenários de 10/30/100 conversas e 2 horas.
- Nenhuma leitura de memória por imagem/textura/IOSurface foi ligada a entidade ou cache específico.

## Referências oficiais consultadas

- [Qt 6.12 — ListView](https://doc.qt.io/qt-6.12/qml-qtquick-listview.html): delegates necessários à viewport e `cacheBuffer`; reutilização demanda reset correto de estado.
- [Qt 6.12 — Qt Quick Performance](https://doc.qt.io/qt-6.12/qtquick-performance.html): custo de objetos QML/JS, `cacheBuffer`, profiling e considerações sobre listas.
- [Qt 6.12 — JavaScript Memory](https://doc.qt.io/qt-6.12/qtqml-javascript-memory.html): diferenças entre heaps/runtime e medições genéricas de memória.
- [Qt 6.12 — QML Profiler](https://doc.qt.io/qt-6.12/qtqml-tooling-qmlprofiler.html): instrumentação de execução QML.
- [Turso 0.8.4 release](https://github.com/tursodatabase/turso/releases/tag/v0.8.4) e fonte local do crate 0.8.4 em `~/.cargo/registry`: versão efetivamente fixada pelo projeto. Não foram recomendadas PRAGMAs do SQLite tradicional sem confirmar suporte no engine.

---

Este relatório não altera código nem afirma que os problemas identificados já foram corrigidos. As linhas referem-se ao estado dos arquivos nesta auditoria e podem mudar com alterações concorrentes na árvore de trabalho.
