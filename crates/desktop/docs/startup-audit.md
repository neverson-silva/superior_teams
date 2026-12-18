# Auditoria histórica de bootstrap, cache local e realtime

Este documento registra a implementação e medições do baseline anterior à
migração de Turso para DecentDB. Referências a Turso e aos adapters antigos são
históricas e não descrevem o backend atual. A arquitetura atual está resumida
em [`reactive-persistence.md`](reactive-persistence.md) e no
[`resumo do adapter RocksDB`](rocksdb-adapter.md); os números deste relatório
não foram medidos novamente após a troca para RocksDB.

Escopo: Superior Teams Desktop, Rust e Turso, na árvore de trabalho auditada. Os números das seções 3–11 documentam o baseline anterior à implementação da seção 12. As novas capturas da seção 12 foram feitas no desktop Linux/Wayland local, com a sessão Microsoft existente, e não são estimativas de produção. As referências são relativas ao crate.

## 1. Arquitetura do recorte histórico

```mermaid
flowchart LR
    GP["GPUI · AppRoot, splash, ChatView"] -->|intents| BE[AppBackend]
    BE -->|mutações em lotes| GP
    BE --> AU["AuthService · keyring / OAuth"]
    BE --> ST["StartupData · bootstrap + adaptador Teams"]
    BE --> ME["MessageEngine · catálogo, sync, paginação"]
    ME -->|porta MessageRemote| ST
    BE --> RT["Trouter · transport, fila e consumidor"]
    RT -->|eventos e recuperação| BE
    ST --> NET["Graph, Chat Service e presença"]
    RT --> NET
    AU --> NET
    ST --> DB["Database · Turso e índice de mensagens"]
    ME --> DB
    GP --> IMG["Cache GPUI de imagens / decode"]
```

| Serviço | Responsabilidade observada | Entrada ativa |
|---|---|---|
| Runner / GPUI | Verifica Wayland e PipeWire, sobe Tokio, cria raiz e janelas | `src/main.rs`, `ui/app/runner.rs::SuperiorTeamsApp::run`, `ui/app/root.rs::open_app_window` |
| AuthService | Restaura existência de refresh token, solicita tokens por audiência sob demanda | `src/auth.rs::restore_session/access_token`; primeiro uso passa pelo fluxo de device code e `app_backend_parts/backend_auth.rs` |
| Bootstrap | Confirma usuário no Graph, escolhe DB, lê estado local, monta payload inicial | `infrastructure/remote/teams/catalog.rs::bootstrap_local`, `app_backend.rs::prepare_local_startup` |
| Barreira da projeção | Segura o trabalho remoto até o GPUI aplicar o snapshot local da geração atual | `application/bootstrap.rs::StartupUiReadinessBarrier`, `ui/app/root/backend_sync.rs::sync_backend` |
| Banco | Migra schema no blocking pool; serializa acesso por mutex da conexão | `infrastructure/local/database/core.rs::open_blocking/run_named` e `turso_adapter.rs` |
| MessageEngine | Salva e relê catálogo, resolve escopo da conta, carrega mensagens e histórico por cursor | `application/message_engine/{catalog,sync,message_pages}.rs` |
| Perfis, seções e presença | Roster em summaries, seção persistida, fotos por chave, presença por conta e validade, enriquecimento remoto | `infrastructure/local/database/{profile,conversations}.rs`, `infrastructure/remote/teams/{avatars,catalog,chat_remote}.rs` |
| Coordenação remota | Gate inicial, catálogo completo, seções, agenda, badges, refresh e sweep | `app_backend.rs::publish_startup_first_frame/refresh_catalog_in_background`, `application/chat_sync_service.rs::sync_sweep` |
| Realtime | Registro, websocket, eventos em memória, reconexão e recuperação | `infrastructure/remote/teams_realtime.rs::run`, `app_backend.rs::start_realtime_listener/recover_after_realtime_loss` |
| Projeção e imagens | Catálogo base + páginas + deltas, grouping, elementos virtuais, cache GPUI | `ui/app/root/{backend_sync,projection_chat}.rs`, `ui/chat/{mod,chat_list_item,lru_image_cache}.rs` |

## 2. Sequência do baseline até o primeiro frame

```mermaid
sequenceDiagram
    participant P as Processo / AppRoot
    participant S as Splash / GPUI
    participant B as AppBackend / Tokio
    participant R as OAuth / Graph / ChatSvc
    participant D as Turso
    participant T as Trouter
    P->>P: Runtime, AppRoot, preferências e entidades
    P->>S: Solicita splash e inicia loop de mutações / intents
    P->>B: initialize
    B->>B: Keyring, invalida trabalho anterior
    B->>R: Token e Graph /me
    R-->>B: Identidade confirmada
    B->>D: Open, migrações e escrita do perfil
    B->>D: Página local, seções e membros, fotos/presença, seleção, mensagens e badges
    D-->>B: Bootstrap local
    B->>S: Enfileira mutação local (stage 2, autenticado)
    S->>S: sync_backend aplica projeção enquanto splash cobre a UI
    par Janela de reconciliação
        B->>R: Primeira página de catálogo / verifica chat salvo
    and
        B->>R: Mensagens recentes do chat salvo
    and
        B->>R: Activity feed
    end
    B->>D: Persistência, releituras locais e composição do gate
    B->>S: Enfileira stage 3 / startup_ready; pode substituir catálogo
    S->>S: Finished, animação/timer 205 ms e rechecagem
    S->>S: Abre janela de AppRoot, render de ChatView
    S->>S: Handle confirmado e splash encerrado
    Note over B,T: Em paralelo à saída do splash, após gate e releituras locais
    B->>T: Registro, transporte e consumidor
    B->>R: Catálogo paginado, seções, perfis e refresh
    B-->>S: Páginas e deltas posteriores
```

A ordem relativa entre abertura da janela e início da conexão realtime não é fixa. No primeiro login, `complete_sign_in` termina a autorização, chama o mesmo preparo local e entrega o plano para o mesmo refresh. A raiz cria as entidades antecipadamente. Em `AppRoot::start`, o splash é solicitado, `initialize` é disparado e em seguida o loop consumidor é instalado. As mutações são recebidas com canais já criados, drenadas até 64 por atualização e aplicadas em ordem antes de `sync_backend`. Não há evidência de uma publicação inicial perdida por ausência de observer. A condição de abrir está em `backend_sync.rs::sync_backend` e `windows.rs::open_main_window`. `StartupSplashView::set_state` emite `Finished` ao receber readiness. Os 205 ms existem no despacho para encerrar a animação, não para esperar dados.

## 3. Medições do baseline e critical path

Tempos em segundos desde `application_started`. Cada coluna abaixo corresponde a uma captura, sem inferência de percentil. Cold significa banco novo com credencial existente; não inclui o tempo humano de login nem descarte dos caches do SO. Offline simulado via proxy HTTP(S) local fechado, sem alterar conectividade do desktop.

| Marco | Warm online, baseline | Cold online, baseline com trace antigo | Offline simulado, baseline | Cache envelhecido 30 dias, baseline |
|---|---:|---:|---:| --- |
| Credencial encontrada | 0,178 | 0,253 | 1,267 | 0,334 |
| Graph /me concluído | 1,009 | 1,319 | Falhou antes de abrir o banco | 1,665 |
| Banco pronto | 1,180 | 1,588 | — | 2,289 |
| Consulta local de mensagens concluída | 2,087 (9 mensagens) | — | — | 6,041 (9 mensagens) |
| Referências das fotos locais prontas | 2,096 (59 chaves) | — | — | 6,068 (59 chaves) |
| Estado local entregue ao backend da UI | 2,137 (102 conversas) | — | — | 6,189 (102 conversas) |
| Timeline projetada no GPUI | 2,156 | — | — | 6,243 |
| Gate remoto inicial concluído | 5,952 | — | — | 11,102 |
| Primeiro render da ChatList | 6,342 (40 itens lógicos; 15 visíveis) | — | — | 11,698 (40 itens lógicos) |
| Handle da janela confirmado | 6,577 | — | — | 12,316 |
| Sinal de recuperação realtime | 8,624 (início da recuperação) | — | — | 15,816 (início da recuperação) |

No warm medido o caminho observado foi credencial → Graph → DB → hidratação → ramo mais lento do gate paralelo / persistência → projeção e saída do splash → primeiro render. A fase local levou 0,957 s do DB pronto até o publish. `list_conversations_page` levou 737 ms (1 µs de espera pelo mutex). O gate consumiu 3,834 s e domina a amostra; no trace antigo não há spans suficientes para atribuir toda a duração a uma requisição específica. Houve releitura de catálogo de 696 ms depois do gate, seguida de espera de 636 ms numa consulta de agenda em background. Esse segundo lock não explica o primeiro render. Do gate ao primeiro render foram 390 ms, incluindo a animação de saída; não equivalem integralmente a tempo de GPU.

O cold com trace anterior reproduziu duas vezes um defeito da própria medição: `SUM` sobre tabela vazia retorna NULL e `conversation_inventory_counts` exigia inteiro; o erro observado foi `expected INTEGER, got Null`. A instrumentação agora normaliza agregações vazias e torna o inventário observacional. Esse dado não sustenta uma afirmação de quebra no fluxo de produto sem trace. Uma tentativa concorrente falhou no lock do arquivo Turso; o warm acima foi coletado com a instância anterior fechada.

O trace prévio só mede render lógico, referências de imagens e a confirmação do handle. Nenhum desses sinais comprova apresentação pelo compositor ou um frame consistente. O warm medido **falha** no contrato de completude abaixo. A execução offline falhou entre início do Graph /me e o primeiro erro de bootstrap, observado antes de 2,310 s. Na simulação de cache envelhecido, uma cópia fechada do banco teve 161 linhas de `conversation_sync` marcadas com 30 dias de idade, mantendo credencial e conversas. O catálogo caiu novamente de 102 para 39 pré-frame e cresceu para 48, 89 e 181 após a abertura (às 24,683, 27,883 e 35,566 s). A captura ocorreu com compilações concorrentes. A diferença de latência não pode ser atribuída à idade. A simulação não cria um backlog remoto de 30 dias nem prova a cobertura do replay.

### Captura com a instrumentação nova

Uma execução extra por cenário, em cópias isoladas para o DB. Segundos desde o início do processo. A medição do primeiro render precede o marker de paint e é o ponto da amostra de RSS/contadores nessa linha.

| Marco | Warm instrumentado | Cold instrumentado | Offline instrumentado |
|---|---:|---:|---:|
| Banco pronto | 1,378 | 1,322 | — |
| Referências de fotos locais | 1,927 (52 chaves) | 1,349 (0 chaves) | — |
| Hidratação entregue | 1,947 (102 conversas) | 1,355 (0) | — |
| Timeline do chat projetada | 1,956 (9 mensagens) | 4,507 (seleção com 0 mensagens) | — |
| Gate remoto inicial | 5,327 | 4,504 | — |
| Primeiro render da lista | 5,627 | 4,822 | — |
| Primeiro paint GPUI | 5,734 | 4,941 | — |
| Transporte realtime pronto | 7,695 | 6,929 | — |
| Primeira página da reconciliação de catálogo posterior | 10,109 | 9,842 | — |
| Reconciliação completa / primeiro frame consistente pelo contrato | Não observados | Não observados | Não observados |

No warm, os três ramos do gate foram catálogo **2,941 s**, mensagens **2,372 s** e activity feed **3,366 s**. O activity feed terminou por último e determinou a espera do join nessa rodada. O gate completo levou 3,391 s. No cold foi novamente activity feed, 3,132 s, contra 2,784 s de catálogo. O publish pós-gate warm repetiu **102 → 39**. No offline, a credencial foi encontrada em 0,305 s e o bootstrap falhou antes da abertura do DB novamente. O cold com o agregado corrigido completou o caminho até paint.

| Métrica | Warm | Cold |
|---|---:|---:|
| Queries / executes / batches na entrega local | 404 / 9 / 7 | 52 / 10 / 11 |
| Queries / executes / batches no primeiro render | 818 / 151 / 27 | 583 / 125 / 23 |
| Tentativas HTTP amostradas na entrega / primeiro render / transporte pronto | 2 / 15 / 29 | 2 / 16 / 42 |
| RSS em DB pronto / entrega local / primeiro render, MiB | 311 / 367 / 407 | 352 / 355 / 395 |
| Operações DB até o primeiro paint, espera mediana / máxima de mutex | 50, 1 µs / 186 ms | 44, 1 µs / 6 ms |
| Transações até o primeiro paint, mediana / máxima | 11, 29 / 64 ms | 7, 34 / 36 ms |
| Lotes de mutações / projeções backend / sinais de invalidação de lista/timeline até paint | 5 / 8 / 3 | 4 / 7 / 2 |
| Render de raiz principal / ChatView até paint | 1 / 1 | 1 / 1 |

A consulta warm da página local foi de **456 ms** com 1 µs de fila no mutex. A espera de **186 ms** foi de uma consulta de agenda disparada depois do gate, antes do paint. Os contadores incluem a introspecção de schema e o inventário opt-in. Nem o warm nem o cold executaram decode base64 na primeira pintura; isso não revela sozinho se arquivos de fotos terminaram de decodificar. RSS é sensível ao backend gráfico, perfil de compilação, estado de cache e processos concorrentes. As rodadas não sustentam comparação percentual de performance entre binários.

### Imagens em disco na primeira pintura

Uma captura warm adicional isolou os resultados de `RenderImage` no cache da barra lateral. No primeiro paint, **6,547 s**, as **41 chamadas** da barra lateral estavam pendentes. No paint seguinte, **6,600 s**, as **41 chamadas** retornaram imagens prontas, cerca de **53 ms** depois. Nenhuma falha apareceu nessas duas pinturas. Chamadas não equivalem a 41 arquivos distintos nem medem o upload/present da GPU. A captura confirma que as referências no banco estavam disponíveis antes dos pixels, e que o carregamento de arquivo/asset ocorreu após a janela começar a pintar. Não explica, por si só, atrasos longos de avatares em outros catálogos.

## 4. Diagnóstico por evidência do baseline

| Achado | Caminho e impacto |
|---|---|
| **P0 · Regressão de catálogo antes do primeiro frame, observada.** | `bootstrap_local` lê 100 summaries e agrega 2 rows locais. `publish_startup_first_frame` chama `refresh_startup_chats`; `refresh_first_chat_page` salva a página, atualiza a ordem, relê **só** os IDs remotos e guarda nextLink em RAM. O gate chama `set_conversations_json` e `sync_backend` troca a base. Trace: 102 → 39, com 98 remoções e 35 adições, apesar de `has_more=true`. O render apresenta 40 modelos incluindo item sintético; o catálogo paginado e seções continuam em background. Ausência em primeira página não constitui remoção autoritativa. |
| **P0 · Offline bloqueado antes de qualquer hidratação.** | `AuthService::restore_session` só verifica o segredo; `bootstrap_local` exige `/me` para derivar o DB por hash do ID. `cached_current_user_profile` existe dentro do banco que ainda não foi localizado. O fallback de catálogo cobre falha posterior de rede, não essa dependência. Não abrir um banco escolhido por heurística de arquivo mais recente: violaria o isolamento de conta. |
| **P1 · Gate parcial e com efeitos fora do orçamento.** | `publish_startup_first_frame` usa deadline de 5 s nas três operações remotas, depois pode esperar o commit de activity sem o mesmo deadline e faz leituras de 75 ms; falhas de avatar/hidden/unread são opcionais. Se a seleção mudou e o deadline acabou, a timeline pode ser publicada vazia. `local_snapshot_ready` representa “há dados” e não decide readiness; um banco vazio válido precisa de resultado explícito. |
| **P1 · N+1 de previews apesar de summary persistido.** | `list_conversations_page` e `conversations_for_ids` chamam `merge_conversation_preview` por conversa sob a mesma conexão. Caminho comum executa lookup de conteúdo da última mensagem, releitura de preview/data de `conversations`, e nova busca da última mensagem completa. Há caminhos condicionais de recuperação de título/roster. Uma página de 100 implica aproximadamente 300 queries adicionais apenas nesse ramo, não 300 round-trips HTTP. O trace antigo mede 737 ms nessa operação. |
| **P1 · Catálogo, seção, preferências e unread sem revisão comum.** | Leituras separadas e writes independentes em `bootstrap_local`; IDs faltantes podem vir de `load_section_chats` depois do gate. `clear_local_read_overrides` roda antes da leitura do snapshot. O efeito sobre cada chat depende do estado dos campos; validar com fixtures de marcadores offline. `has_more_chats(false)` ignora o `cached_page.has_more` durante o publish local e pode permanecer falso se o gate remoto falhar. |
| **P1 · Dados de avatar e pixels prontos são marcos distintos.** | Fotos vêm de queries em lote de 400 IDs em `profile.rs::cached_profile_photos` e são projetadas como strings. Esse lookup também verifica arquivos, migra inline para disco e remove registros de cache faltantes sob o mutex do DB. O chat salvo fora da primeira página pode entrar **depois** da coleta dos IDs de avatar/presença. O ramo remoto de primeira página relê avatares com timeout, mas a renderização usa `avatar_image_source`, base64 sob mutex em `decoded_data_image` e assets GPUI com carregamento/decodificação assíncronos. A foto válida pode estar em DB/disco sem pixels na primeira pintura. Falha de arquivo ou decode em avatares específicos, e tempo de GPU/CPU atribuído a ela, exigem a evidência adicional do loader. |
| **P2 · Projeção é parcialmente incremental, com trabalho linear.** | `UiDispatcher` transporta mutações e `Arc<str>`; `sync_backend` decide por revisões/identidade de Arc, consome batches de perfil e presença, transforma JSON/ordena e copia modelos quando muda o catálogo. `ChatView` calcula layout por seção e emite elementos para viewport + overscan. O warm mediu uma projeção local de 21 ms. O custo não explica sozinho os segundos do bootstrap. Os canais de backend/intents são unbounded, apesar de consumir 64 por lote; isso não é limite de fila. |
| **P2 · Contenção estrutural, localizada.** | `run_named` chama `spawn_blocking` e compartilha mutex; não há bloqueio do event loop GPUI pelo SQL. Queries grandes e commits concorrem em fila, observado em agenda. Há também uma consulta `pragma_table_info('presence_snapshots')` em **cada** `run_named` e um ALTER condicional após a operação. O trace antigo registrava `exec_us` antes desse trecho, subestimando o tempo total com o lock. A instrumentação nova inclui esse custo; mover a migração para `open_blocking` é candidato de fase 2. A espera pode começar antes do worker (medida separadamente). Mesmo após cancelar um futuro por timeout, uma operação `spawn_blocking` já iniciada pode terminar e persistir dados. |

Nomes: `conversation_from_row` desserializa `avatar_members_json`; `merge_conversation_preview` combina nomes/roster local e a última mensagem, e a UI combina perfil e grupos da projeção. O enriquecimento posterior tem utilidade para identidades ausentes ou alteradas, mas não deve descartar a resolução local válida. Não há prova de um N+1 HTTP obrigatório para toda a primeira lista. Não encontrei um ciclo de serviços bloqueando essa rota; o bloqueio de identidade é dependência linear.

## 5. Banco e modelo de leitura

- O modelo de leitura **já existe em parte** em `conversations`: título, preview e sua data, `sidebar_activity_at`, ordem, unread, roster e metadados de avatar. As queries leem essas colunas, compõem estado ativo/mute e recalculam previews. `conversations_for_ids` e lookup de fotos usam lotes; o N+1 comprovado acima é interno à composição de preview.
- A primeira página usa `LIMIT 101 OFFSET 0`; a ordem tem componentes `IS NULL`, atividade e desempate por ID. A próxima página da rede usa nextLink opaco. O sweep local usa ID como cursor, e mensagens usam índice `messages_by_chat_order(chat_id, created_at, id)`. O plano da query real, executado com a biblioteca Turso vinculada ao app, mostrou `SCAN conversations AS c`, buscas de mensagens de reunião por `sqlite_autoindex_messages_1`, subquery correlacionada de preferência e `USE SORTER FOR ORDER BY`. A consulta de última mensagem usou `messages_by_chat_order (chat_id=?)`. O cliente SQLite do sistema rejeitou a extensão FTS do schema, por isso seu resultado não foi usado.
- `save_recent_chat_message_page` faz commits batelados de mensagens, depois outro commit para preview e `conversation_sync`; leituras podem observar estado intermediário. `save_conversations` também separa lotes e a atualização de ordem executada pelo engine. O resultado não é uma única revisão da janela local.
- Use primeiro a tabela existente e transforme o merge de preview em atualização derivada transacional para os chats afetados. Comparar a semântica de eventos de roster, aplicações, mensagens excluídas, aliases e unread local antes de retirar os lookups. Fazer backfill paginado por versão. Adicionar índice/cursor de ordenação após medir o plano Turso. Uma nova tabela de projeção só se justifica se a derivação/versão não couber de modo seguro na tabela ou houver ganho mensurado.

## 6. Corridas e janelas de inconsistência comprovadas no código

| Interleaving possível pela implementação | Proteções existentes e limite |
|---|---|
| O fetch inicial pode ler o remoto antes de um novo evento; o Trouter só começa depois do gate e de releituras. | A lacuna de observação é comprovada pela ordem de chamadas. Perda definitiva de um evento nessa lacuna não foi reproduzida. Reconnect, indicação de perda e sweep reduzem o risco, mas não há cursor comum provando cobertura. |
| ACK de frame push sai antes de mapear, enfileirar ou salvar. O processo pode cair entre ACK e commit; a fila de 64 pode lotar. | `RealtimeEventPublisher::send` sinaliza overflow para eventos recuperáveis e o consumidor agenda recovery. Estado de overflow é volátil. ACK local não comprova commit, e `trouter.processed_message_loss` também precede a reconciliação. `teams_realtime.rs`, handler do frame `3` e do frame `5`. |
| Mensagens dos lotes podem ficar visíveis entre o commit dos inserts e o commit do preview/cursor; o processo pode reiniciar nesse ponto. | `save_recent_chat_message_page` atualiza checkpoint por último, evitando a direção mais grave (cursor avançar antes dos inserts), mas a projeção pode ficar temporariamente antiga e o reprocessamento precisa ser idempotente. |
| Timeout/cancelamento de catálogo pode se intercalar com a persistência já entregue ao worker, deixando rows gravadas sem cursor/publicação correspondente. | O mutex do engine serializa catálogo/paginação e a geração protege vários publishes. Nenhuma dessas proteções transforma commits anteriores em rollback. |
| Mutações de presença são enfileiradas antes do write de cache. | `publish_presence_snapshots` verifica a geração no publish, mas uma falha do banco pode deixar estado visto na sessão sem persistência. Para presença efêmera pode ser aceitável; para summaries duráveis o contrato deve exigir commit primeiro. |
| A restauração enfileira a mutação local sem a mesma guarda de geração interna aplicada ao gate e aos deltas. | `backend_auth.rs::initialize` limpa slots globais, restaura e grava slots em `prepare_local_startup`; a closure inicial aplica o resultado ao ser consumida. Se retry ou troca de sessão se sobrepuserem nesse intervalo, os checks tardios não protegem os slots/publicação inicial. Interleaving verificável por código; não foi induzido na conta usada. |

Redução observada de catálogo é um erro determinístico de substituição parcial, independente de corrida. A janela de seleção pós-sync tem proteções de ID e geração em `realtime_event_still_targets_selected_chat` e no restore deferido. Não foi comprovada publicação de mensagens de um chat na timeline de outro.

## 7. Garantias do handoff atual

- **Transporte.** O estado `connected` vem após registro dual disparado por `trouter.connected`, antes de garantir presença ou de concluir recovery. Há reconnect e recuperação por `MessageLoss` e overflow. `recover_after_realtime_loss` faz um sweep de catálogo + lote de até 8 chats e reconcilia o chat ativo; o worker periódico dá continuidade. Isso não é replay desde um offset persistido.
- **Checkpoints.** O catálogo usa nextLink em RAM sob mutex. O banco registra `conversation_sync.older_next_link/last_sync_at`; o caminho ativo de página recente define `delta_next_link=NULL`. O cursor de histórico e a marca de última tentativa não significam cobertura de eventos. Como referência dentro do próprio crate, `Database::apply_calendar_delta` salva upserts, `@removed` e token de agenda em transação comum. Esse contrato é do calendário.
- **Idempotência e ordenação.** Mensagens têm PK `(chat_id,id)` e upsert evita parte de writes iguais. O guard compara `modified_at` quando existe e aceita exclusão explicitamente; um replay com timestamp igual e payload diferente não tem desempate explícito. Campos de summary como preview/data permitem update sem condição geral de versão, enquanto `sidebar_activity_at` é monotônico. A cobertura de versões do provedor é incerta e a proteção não se estende automaticamente a todos os campos.
- **Exclusões.** Mensagens marcadas `deleted` e flags de ocultação são tratadas no armazenamento. Ausência de mensagem antiga fora da janela recente e ausência em página parcial de catálogo não são sinais de delete. Verificar retenção de tombstone, versões iguais e remoção definitiva com replay de fixtures. Não há prova de ordenação global entre REST e push.
- **Protocolo.** O cliente atual usa Trouter e ChatSvc; não há contrato público verificado de replay durável, exactly-once, retenção ou cursor compartilhado nesses caminhos. O Graph documenta nextLink/deltaLink, permissões e limites próprios, e recomenda resync para assinaturas removidas. Isso não se transfere ao Trouter. Não adotar endpoint ou novos scopes sem validar suporte no tenant e no modo de autenticação. [Graph chatMessage delta](https://learn.microsoft.com/en-us/graph/api/chatmessage-delta?view=graph-rest-1.0) · [Graph lifecycle notifications](https://learn.microsoft.com/en-us/graph/change-notifications-lifecycle-events)

## 8. Arquitetura alvo e máquina de estados

```mermaid
flowchart TD
    AUTH["Credencial + vínculo local verificado da conta"] --> COORD["BootstrapCoordinator (application)"]
    COORD --> DB["LocalSnapshotReader · revisão estável Turso"]
    COORD --> RT["Supervisor realtime · estado e lacunas"]
    RT --> WRITE["Reconciliador · writes, tombstones e checkpoint"]
    WRITE --> DB
    DB --> A["Preparar imagens locais do viewport · limite de bytes e concorrência"]
    A --> G["Validar snapshot tipado e transferir para AppRoot"]
    G --> UI["Primeira janela · snapshot de uma revisão"]
    WRITE -->|deltas após commit| UI
```

Manter um supervisor por geração e por conta no nível application. Ele é dono de tarefas, cancelamento e publicação. O adaptador Teams não deve escolher quando a UI abre. Cancelar antes de iniciar uma operação e conferir geração na entrega, com isolamento também no write antigo que já começou. Usar paralelismo somente entre dependências independentes: presença e calendário podem progredir sem competir pela prioridade da leitura principal. Nenhum worker pode remover a base local com uma página parcial.

```mermaid
stateDiagram-v2
    [*] --> RestoringSession
    RestoringSession --> NeedsSignIn: sem vínculo seguro ou credencial
    NeedsSignIn --> RestoringSession: login confirmado
    RestoringSession --> OpeningStore: conta associada com segurança
    OpeningStore --> Hydrating: migração concluída
    Hydrating --> PreparingViewport: snapshot local validado
    PreparingViewport --> ReadyLocal: recursos preparados
    ReadyLocal --> Running: entrega única e abre janela
    Running --> Running: deltas posteriores à revisão inicial
    OpeningStore --> RecoverableError: banco indisponível
    Hydrating --> RecoverableError: snapshot obrigatório inválido
    RecoverableError --> RestoringSession: retry / nova geração
    Running --> RestoringSession: troca de conta
```

Em paralelo, sync usa `Offline → Connecting → CatchingUp → Live`, com retorno a `CatchingUp` por lacuna e a `Offline` por falha. `Connected` identifica transporte. `Live` exige continuidade comprovada para aquele escopo; na falta de evidência suficiente expor `BestEffort`/pendência e manter sweep. Splash mostra progresso pelos estados reais; animação é apresentação e pode sobrepor a janela pronta, sem depender de um timer de hidratação.

### Contrato formal da readiness barrier

Uma única entrega `InitialUiSnapshot(account, generation, store_revision, quality)`, validada e instalada antes de abrir a janela. Condições simultâneas:

| Condição | Verificação e fallback |
|---|---|
| Conta e DB | Vínculo entre sessão e conta/tenant obtido de confirmação anterior protegida ou de autenticação atual. Schema e conta da base validados; sem vínculo comprovado, pedir autenticação. Vínculo anterior não prova que a credencial continuará aceita online. |
| Preferências e catálogo | Preferências/densidade/tema/filtros carregados. Primeira janela local + cursor, ordenação estável, IDs únicos. Catálogo vazio válido tem marcador explícito. Resultado parcial do provedor não substitui catálogo local. |
| Seções, previews e contadores | Favoritos/customizadas, materialização dos IDs necessários, previews e unread/mute derivados da mesma revisão. Itens comprovadamente ocultados ficam fora. Ausências no cache devem ser representadas explicitamente; ausência em página remota parcial não remove itens. |
| Identidades e avatares | Nomes e roster locais aplicados. Preparar/decode dos avatares locais válidos para o viewport inicial e um overscan limitado. Para inexistente, expirado conforme política ou ilegível, usar fallback estável com motivo contabilizado. Não esperar fetch remoto de avatar. |
| Chat ativo | Seleção aplicável resolvida à mesma revisão. Página recente durável + cursor, ou vazio/sem cache explícito. Sem seleção, estado explícito. Não reutilizar a timeline anterior após trocar o ID. |
| Render | GPUI instala snapshot e versão em lote. Primeiro paint registra geração, revisão e invariantes, distinguindo o resultado do present/backend gráfico. Comparar IDs/ordem/contagens com snapshot em fixture por assertions sem logar conteúdo. |

O local é obrigatório mesmo quando a rede está disponível. Como parâmetro inicial para experimento, permitir **até 300 ms adicionais** de espera remota depois de `ReadyLocal`, incluindo persistência observável e apenas se uma revisão íntegra já estiver disponível para instalar. Em timeout, abrir com a revisão local e continuar; nenhuma segunda janela de espera. Cold com zero cache abre um estado vazio consistente e explícito, com sync visível. Um erro obrigatório do DB apresenta recuperação no splash em vez de fingir sucesso. Sessão inválida confirmada limita acesso conforme a política de segurança da conta.

## 9. Estratégia de reconciliação proposta

1. Subir consumidor e tentar registro assim que o vínculo de conta permitir. Ao mesmo tempo, servir snapshot local. Ao conectar, estabelecer escopos e abrir uma janela de recuperação; eventos do bootstrap viram invalidações coalescidas por conta/chat (ou inbox durável se o contrato permitir).
2. Em provedor com replay comprovado, usar cursor de evento durável e high-watermark por escopo; consumir até a marca, aplicar duplicados com idempotência e drenar pendências. Em Trouter atual, usar notificações como sinal para leitura autoritativa; repetir sobreposição após conectar e quando houver mudança durante a consulta. Sem watermark comum, a garantia oferecida é convergência sob recuperação, não ausência absoluta de lacuna.
3. Uma transação aplica versão/tombstone, atualiza summary, grava dedupe/checkpoint e retorna os IDs alterados. Se o volume exigir chunks, checkpoint por página só no commit final, com chunks idempotentes e revisão publicada somente após fechar a página. Distinguir checkpoints de histórico, reconciliação e eventos. Não avançar o escopo quando o servidor não comprovou cobertura.
4. Após commit, publicar deltas por revisão e somente dos IDs afetados; se houver overflow ou revisão faltante, pedir releitura local da janela materializada. Limitar fila, lote de DB, cachê por bytes, concorrência de imagens e sweep. Persistir “recovery pending” quando necessário e priorizar chat ativo/viewport, sem abandonar o restante.
5. Retomar em reconnect e cursor rejeitado, com janela sobreposta e backoff limitado. Quando a retenção/ordem do endpoint for insuficiente, escalar para rescan controlado com avaliação de deletes somente por resposta autoritativa. Não tratar um ACK de transporte como transação de dados.

## 10. Roadmap, aceitação e plano de regressão

| Fase | Mudança | Aceitação |
|---|---|---|
| 0 · Baseline | Capturas com trace, fixture de cache e de rede, diagnóstico de Turso | Pelo menos 10 rodadas por cenário para iteração; 30 para gates p95. Comparar também trace off para medir perturbação. |
| 1 · Conta e publish local | Vínculo de conta offline, snapshot tipado e gate. Eliminam troca de base por página parcial | Em fixture aquecida online/offline, 100% dos primeiros paints correspondem à revisão esperada. Zero snapshots de outra conta, zero mutações locais tardias em 5 s com rede bloqueada; zero requests obrigatórios antes do primeiro paint warm offline. |
| 2 · SQL e imagens | Query de summary indexável, projeção derivada por write, decode local limitado e lazy media | Para viewport com até 30 imagens, 100% das imagens locais válidas têm pixels no primeiro paint. Sem N+1 na consulta de previews; contagem de SQL cresce por lote fixo, não por conversa. Primeira janela de mensagens ≤50, paginação por cursor. |
| 3 · Handoff | Recuperação persistida, versionamento/tombstones, inbox ou invalidação coalescida | Duplicatas e reordenação não ressuscitam itens. A sequência com perda e reconexão converge para a fonte autoritativa do fixture; crash em qualquer ponto retoma sem avançar checkpoint além do commit. |
| 4 · Orçamentos | Ajuste no hardware de referência, sem manter catálogo completo em memória | Metas iniciais depois da fase 0: warm/offline p95 ≤1,5 s até paint lógico consistente, ou orçamento revisado com baseline instrumentado; ≤100 summaries regulares e elementos limitados ao viewport + overscan. RSS p95 até 10% acima do baseline equivalente, com budget revisável só por evidência. |

Testes planejados:

- **Unitários puros:** transições e cancelamento por geração, validador aceita vazio legítimo, rejeita conta errada/ID sem referência/revisões mistas; comparador de versão e merge/tombstone.
- **Integração com Turso real:** migração e banco vazio com trace on/off, crash entre chunks/commit, falha de schema/lock, cursor antigo, previews de roster/media/exclusão, seções com chat fora da primeira página e chaves fora do roster inicial. Seed de 1k/10k/100k conversas com histórico grande e distribuição de timestamps empatados. Capturar planos do próprio engine.
- **Contratos de rede simulados:** Graph indisponível no warm, credencial expirada/rejeitada, catálogo parcial sem sobrepor base, seleção salva fora da primeira página, sessão trocada com fetch pendente, perda antes/durante/depois do register, fila cheia, duplicate/reorder/delete, cursor expirado depois de longa desconexão. Barreiras determinísticas no simulador, sem sleeps de sincronização.
- **GPUI:** capturar modelo e paint inicial, contar renders e notificações por tipo; provar que arquivo local de avatar válido aparece no primeiro paint, corrupto tem fallback definitivo; testar seleção e mudança de escala/viewport. Instrumentar decode até `RenderImage` e backend present antes de transformar paint lógico em SLO visual.
- **Regressão de performance:** repetir base com cache real sanitizado ou fixture reproduzível com atraso e cardinalidade definidos. Comparar p50/p95, RSS e CPU por etapa, lock, queries e HTTP. Uma rodada de reabertura online real após desconexão planejada complementa o simulador quando houver ambiente de conta de teste.

## 11. Instrumentação e reprodução

Ativar com `SUPERIOR_TEAMS_STARTUP_TRACE=1`. Usar um diretório privado para a captura. O prefixo `[STARTUP_TRACE]` agrega duração monotônica, geração, operação e contagens. Não inclui payload de conversa, e-mail, URL de mídia nem credenciais. Logs gerais do aplicativo possuem outro contrato e não entram nesta coleta.

| Sinal | Limite da interpretação |
|---|---|
| `database_ready`, `local_snapshot_ready`, `state_hydration_completed`, `avatar_bootstrap_ready`, `startup_avatar_pixels_ready` | Banco, snapshot transacional, publicação do backend, metadados de fotos e pixels locais. `cached_photos` conta chaves inclusive cache negativo. |
| `startup_ready`, `first_complete_chat_list`, `startup_ui_snapshot_applied`, `first_render`, `first_main_paint` | Prontidão local, projeção instalada, renderização virtualizada e construção da cena GPUI. `first_main_paint` não confirma apresentação pelo compositor. |
| `startup_projection_barrier_released`, `startup_realtime_handoff`, `realtime_transport_ready` | Espera até a projeção local ser aplicada, resultado do orçamento do handoff e prontidão do transporte. `continuity_verified=false` indica que não há watermark/replay durável comprovado. |
| `remote_sync_started`, `remote_sync_completed`, `remote_sync_failed` | Reconciliações de catálogo, perfil, presença e demais entidades executadas após a barreira local. Não agregue tarefas distintas usando apenas a contagem total de HTTP. |
| `db.operation` e `db.transaction` | Tempo enfileirado antes de executar no blocking pool, espera pelo mutex e duração da operação; transação medida do BEGIN bem-sucedido até commit ou rollback. Um batch pode conter mais de uma statement. Contadores de chamadas incluem introspecção, migrações e as queries opt-in do trace. |
| `http_attempts_sampled` | Tentativas acumuladas nos adaptadores de auth, Graph, catálogo/mensagens ChatSvc, seções, avatares, mídia, agenda, presença, authz e registro realtime instrumentados. Não conta WebSocket, redirects internos ou clientes fora desse conjunto. Não usar como total no fio. |
| `rss_kib` | RSS do processo no Linux por etapa; inclui heaps, páginas mapeadas e bibliotecas. Não mede VRAM nem tamanho retido por cada estrutura. |
| `avatar_compressed_decode`, `sidebar_image_asset`, `main_paint` | Tempo/sucesso do decode base64 inline e estado de cada chamada de asset da barra lateral agrupável por paint. Contagens de calls podem repetir a mesma foto. `ready` significa que o loader entregou um `RenderImage`. |
| `backend_mutation_batch`, `render_invalidated`, `main_root_render`, `chat_view_render`, `first_main_paint` | Volume de mutações, invalidações de catálogo/mensagens já observadas no backend e renders. Paint é callback de construção da cena GPUI. Nenhum desses sinais substitui ACK do compositor ou validação do snapshot. |
| `realtime_transport_ready`, `realtime_loss_recovery_completed` | Readiness do transporte e término de uma tentativa de recovery. Não inferir cobertura completa a partir desses marcos. |

Com a instância anterior fechada, executar o binário do mesmo perfil para todos os cenários. Com credencial existente e diretório vazio em `SUPERIOR_TEAMS_STARTUP_TRACE_DATA_DIR`, exercitar cold start sem alterar o banco principal. Warm com cópia exige snapshot do banco fechado, incluindo WAL se existente, preservando o nome por conta. Para simulação offline, aplicar um proxy HTTP(S) fechado apenas ao processo e conferir que falhou antes do COMMIT de identidade. Para longo período desconectado, envelhecer checkpoints apenas em cópia e usar fixture de servidor com mudanças conhecidas para medir cobertura real. Publicar número de repetições, perfil de compilação e divergências de cenário ao comparar.

```bash
umask 077
set -o pipefail
SUPERIOR_TEAMS_STARTUP_TRACE=1 ./dev --no-trace 2>&1 |
  rg --line-buffered '^\[STARTUP_TRACE\]' > startup-warm.log
```

O trace emite contagens cumulativas nos marcos, que permitem obter o delta por etapa. Como alguns trabalhos concorrem, o delta por janela de tempo pode incluir agenda, fotos e presença em paralelo. Para custo por consulta usar os rótulos de operação e os planos da seção 5.

Capturas brutas desta investigação em `/tmp/superior-startup-audit.2BMBIT`: `warm-baseline.log`, `cold-baseline.log`, `offline-baseline.log`, `aged-baseline.log`, `warm-instrumented.log`, `cold-instrumented.log`, `offline-instrumented.log` e `avatar-warm.log`. As cópias do banco usadas durante a coleta ficam no diretório privado de trabalho e não fazem parte do diff.

Validação do baseline: build do binário Linux, execuções reais no desktop e `git diff --check`. A validação da implementação está na seção 12. Os planos de teste permanecem registrados; eles não foram executados nesta etapa.

## 12. Implementação e verificação pós-refatoração

As seções 1–11 preservam a arquitetura, os números e os problemas do baseline. Os itens abaixo descrevem o código atualmente implementado e medições posteriores às mudanças.

### Pipeline atual

```mermaid
sequenceDiagram
    participant P as Processo / AppRoot
    participant A as Auth / Bootstrap local
    participant D as Turso
    participant G as GPUI / ChatView
    participant T as Trouter
    participant R as Reconciliação remota
    P->>A: Restaurar sessão e geração
    A->>A: Resolver ID protegido no keyring (Graph /me só sem vínculo prévio)
    A->>D: Abrir DB da conta e validar vínculo
    A->>D: Uma read transaction: página, seções, seleção, mensagens, unread e activity
    D-->>A: Snapshot local + cursor
    A->>D: Fotos/presença locais em lotes
    A->>A: Decodificar imagens limitadas em spawn_blocking
    A->>G: Publicar snapshot, estado pronto e pixels
    G->>G: Instalar imagens e projetar ChatList / chat selecionado
    G-->>A: StartupUiReadinessBarrier(generation) aplicado
    A->>T: Iniciar listener antes das consultas de reconciliação
    T-->>A: Esperar conexão até 3 s após projeção; continuidade não comprovada
    A->>R: Catálogo (até 3 páginas / 45 s), perfil, presença e activity
    R->>D: Persistir commits
    R->>G: Publicar páginas/deltas sem substituir a base local por uma página parcial
```

O pipeline local é coordenado por `backend_auth::initialize` / `prepare_local_startup`; `StartupUiReadinessBarrier` impede a reconciliação secundária de competir com a primeira projeção GPUI. A barreira é por geração: retry ou troca de sessão não libera trabalho antigo. O listener realtime é iniciado antes das consultas ao catálogo; a reconciliação espera até **3 s** por `connected`, sempre em background. Se o transporte não confirmar, o sync continua em best effort e a janela não espera.

### Correções aplicadas

| Problema do baseline | Correção no código atual |
|---|---|
| DB escolhido dependia de `/me` remoto, impedindo abrir o cache offline antes de saber o ID | ID Microsoft previamente confirmado fica no keyring, separado do refresh token. `prepare_startup_account` valida a associação dentro do DB antes da leitura; DB populado sem associação segura é recusado. Instalações ainda sem vínculo precisam de `/me` uma vez para migrar a associação. |
| Catálogo remoto parcial substituía a página local (102 → 39 observado no baseline) | `ChatCatalog::append_page` mescla/adiciona a página e preserva linhas locais ausentes nela. Remoções dependem de resultado completo/autoridade, não da ausência numa página parcial. |
| Leitura inicial reconstruía preview por conversa e espalhava queries entre operações | `local_startup_snapshot` lê os dados obrigatórios numa read transaction; summaries persistidos são usados diretamente. Seções materializam membros faltantes em lotes. A janela recente do chat selecionado usa até 50 mensagens e cursor. |
| Fotos tinham referência antes dos pixels; decode ocorria no fluxo visual | Fotos persistidas para o working set inicial são preparadas fora da thread GPUI como `RenderImage`, com até 128 fontes e cache LRU de até 2 MiB. O chat ativo tem prioridade; a captura real preparou 42 imagens locais. |
| Gate remoto e estado de “tem dados” eram confundidos com readiness | `startup_ready` significa que o snapshot local tipado retornou com sucesso; snapshot vazio válido também abre. Preferências são carregadas ao criar a janela. Rede não é condição da janela principal. |
| Trabalho remoto podia começar antes do GPUI instalar o snapshot e disputar a janela de publicação | `StartupUiReadinessBarrier` só libera as tarefas secundárias depois que `sync_backend` instala a lista completa e as mensagens do snapshot da mesma geração. |
| Race de retry/sessão podia aplicar publicação local atrasada | Publicações de restore/login e trabalho remoto verificam a geração antes de alterar estado; a barreira também é monotônica por geração. |

### Medição no desktop

Capturas pós-refatoração feitas com o binário Linux compilado em `dev`. O warm online/offline usou o banco real existente; o cenário vazio usou `SUPERIOR_TEAMS_STARTUP_TRACE_DATA_DIR` em diretório temporário isolado. O cenário offline usou proxy local fechado apenas para aquele processo. Uma captura por cenário; valores não formam percentis.

| Marco desde `application_started` | Warm online real | Warm offline real | DB vazio + offline |
|---|---:|---:|---:|
| Sessão restaurada | 0,139 s | 0,134 s | 0,143 s |
| Banco aberto | 0,335 s | 0,346 s | 0,259 s |
| Snapshot local e seção prontos | 0,435 s | 0,448 s | 0,274 s |
| Pixels de avatares preparados | 0,694 s (42) | 0,710 s (42) | 0,276 s (0) |
| Snapshot publicado e `startup_ready` | 1,437 s (102 conversas / 50 mensagens) | 1,441 s (102 / 50) | 1,450 s (0 / 0) |
| ChatList completa instalada no GPUI | 1,450 s | 1,452 s | 1,450 s |
| Primeiro render lógico da lista | 1,745 s | 1,752 s | 1,742 s |
| Primeiro paint GPUI | **1,884 s** | **1,890 s** | **1,762 s** |
| Transporte realtime pronto | 4,374 s | Não conectou | Não conectou |
| Primeira página remota do catálogo concluída | 12,936 s (39 rows; começou em 4,394 s) | Não disponível | Não disponível |

O primeiro frame warm medido já continha 102 conversas, 3 seções, chat selecionado, 50 mensagens, 29 unread, 79 perfis cacheados, 78 presenças conhecidas e 42 imagens com pixels prontos. A lista tinha 15 itens no viewport, mais 23 elementos virtualizados com overscan. `has_more=true` foi preservado. A primeira página remota (39 rows) só concluiu depois do primeiro paint; o código de merge mantém as 102 linhas locais.

No cenário warm offline, Graph falhou com `auth_token_endpoint_unavailable`, mas o banco real foi aberto e o mesmo snapshot local foi aplicado. No cenário vazio offline, a janela abriu com lista vazia válida. Isso comprova fallback local nesses dois cenários observados; não prova todos os estados de expiração/revogação da credencial.

No warm online, a assinatura começou antes da página remota. O transporte ficou pronto em 4,374 s; a reconciliação do catálogo começou depois do sinal de prontidão e terminou em 12,936 s. O trace mantém `continuity_verified=false`: o protocolo/cliente atual não expõe watermark durável compartilhado. O handoff reduz a janela observada, mas não autoriza alegar entrega sem perda; reconnect, overflow e recuperação continuam best effort.

Na operação `local_startup_snapshot`, a amostra online levou 67,9 ms de execução, com 1 µs de espera de mutex e 16 µs de fila no blocking pool. No primeiro render havia 58 queries, 8 executes, 12 batches e 3 tentativas HTTP instrumentadas. O contador é cumulativo e não cobre todo o fio. RSS foi 268 MiB em `database_ready`, 366 MiB na instalação da lista, 402 MiB no primeiro render e 427 MiB quando o realtime ficou pronto; RSS inclui runtime, GPUI, bibliotecas e páginas mapeadas, sem atribuição por estrutura. O trace não mede VRAM nem confirmação visual do compositor.

O baseline warm instrumentado registrou primeiro paint GPUI em 5,734 s; a amostra online pós-refatoração marcou 1,884 s. A diferença bruta de 3,85 s é uma comparação de duas capturas únicas em condições próximas, não um ganho p95. O baseline simulado com cache envelhecido não foi repetido após a implementação. Também não foi executada uma sequência automatizada de perda/reconexão com eventos conhecidos.

### Limites e validação

- `first_main_paint` é a construção da cena GPUI, com `presentation_verified=false`; não comprova o instante em que Wayland mostrou os pixels.
- Warm offline e vazio offline foram observados; o teste pós-refatoração de cache envelhecido, falhas de migração, sessão Microsoft revogada e crash entre commits permanece pendente.
- A query e a sessão foram observadas numa rodada por cenário. Ainda é necessário coletar pelo menos 30 rodadas por cenário para p95 e medir a perturbação do trace ligado/desligado.
- A assinatura começa antes da reconciliação e recebe um orçamento de 3 s para confirmar transporte. Como não há replay cursor comum comprovado, não há garantia de ausência absoluta de lacunas.
- O plano de testes das seções anteriores não foi executado. As instruções locais do crate vedam adicionar ou executar testes sem pedido explícito. `cargo check` e build não substituem testes comportamentais.

Capturas pós-refatoração, sem conteúdo de mensagens, ficaram em `/tmp/superior-startup-refactor-warm-online-handoff.log`, `/tmp/superior-startup-refactor-warm-offline-final.log` e `/tmp/superior-startup-refactor-cold-offline-final.log`. Os DBs vazios usados na captura foram removidos; o banco real permanece no lugar.

Validação pós-refatoração: `cargo check --locked --bin superior-teams-desktop`, `cargo build --locked --bin superior-teams-desktop` e `git diff --check` concluídos sem warnings. Nenhum teste automatizado foi executado.

## 13. Reconciliação contínua e eviction do histórico

O caminho normal abre pela sessão e pelo snapshot local já descritos acima. Depois que a barreira de projeção é liberada, o listener realtime e a reconciliação continuam em background. O worker aplica eviction local antes de aguardar credenciais ou rede e retoma primeiro os envios comprovadamente ainda não iniciados. Invalidações realtime persistidas são processadas em lotes de até oito, com a conversa aberta primeiro, antes de cada página do catálogo. Erros mantêm a invalidação no inbox e aplicam backoff persistido de 1 segundo até 15 minutos, liberando espaço para outros chats enquanto o serviço está indisponível. `message_update` consulta a mensagem pelo ID para também corrigir edições fora da página recente; `thread_update` e `read_receipt` atualizam os detalhes da conversa, e `pins_changed` recarrega os IDs fixados antes de limpar a invalidação. Depois o worker percorre conversas em lotes de até oito, prioriza a conversa selecionada e gira pelo catálogo local para evitar starvation. Há dez segundos entre lotes. Cada conversa só é consultada de novo pelo sweep quando vence sua janela de frescor de 120 segundos; uma ação do usuário força a conversa solicitada sem aguardar a janela. Um catch-up limitado a cinco páginas persiste o cursor seguinte e o último marcador local anterior; a próxima passagem retoma até cobrir essa fronteira, em vez de considerar a página recente como prova de que o intervalo inteiro foi reconciliado. O catálogo recebe páginas em background e é reiniciado periodicamente. A conversa aberta mantém sua página recente quente no cache durante esses intervalos. A sincronização do chat aberto e a paginação pedida pela UI compartilham dois permits; a fila de background pode usar apenas um, deixando capacidade para a interação.

Histórico remoto completo não é baixado no bootstrap. O cache local mantém páginas com cursores e limites temporais; o carregamento de histórico antigo é sob demanda, com até três páginas remotas por solicitação da UI. Dados de bancos anteriores à indexação de páginas são associados gradualmente, em lotes de até 5.000 mensagens por manutenção, sem uma varredura bloqueante no primeiro frame.

A eviction limita o cache a **3 GB decimais estimados de payload** e remove mensagens com mais de **seis meses**, aplicando o limite que for atingido primeiro. O tamanho estima os campos de mensagem e os índices de busca; não mede RSS nem o espaço exato do arquivo SQLite, e páginas sobrepostas podem fazer a estimativa ser conservadora. A expiração usa `created_at` em UTC e roda em lotes de até 5.000 mensagens associadas a, no máximo, 256 páginas por manutenção. Para o limite de tamanho, páginas antigas e menos acessadas são removidas primeiro e páginas acessadas no último minuto têm uma carência. Mensagens inline recebidas em realtime são separadas em páginas de até 100 itens; assim uma conversa movimentada não renova indefinidamente uma única página gigante. Mensagens pendentes, falhas definitivas, envios de resultado incerto e mensagens fixadas ficam preservadas; conversas marcadas para manter histórico offline ficam fora da eviction. O menu da conversa permite ligar ou desligar essa retenção. Ao remover mensagens, o cursor e a faixa temporal da página ficam disponíveis para baixar aquele trecho novamente quando o usuário rolar o histórico. Uma página parcialmente removida continua registrada como evicted, preservando itens protegidos e o intervalo a recuperar.

A seleção do limite por bytes exclui a conversa inteira quando existe uma linha em `offline_history_pins`; páginas recentemente acessadas também ficam protegidas durante a janela de 60 segundos. A regra de seis meses não usa essa carência.

A cota é lógica: SQLite reutiliza páginas liberadas, mas estas mudanças não encolhem um arquivo que já cresceu. O índice de páginas evictadas conserva cursores/faixas de recuperação e ainda não tem compactação própria; percorrer quantidades extremas de histórico pode aumentar esse metadado. Retenção offline, mensagens pendentes/fixadas, páginas acessadas no último minuto sob o limite de bytes e páginas legadas sem cursor recuperável também podem fazer o payload retido exceder a cota. Páginas legadas sem cursor são preservadas para não criar um intervalo que o caminho de recarga não consegue buscar. Isso ainda não é uma política de compactação física.

Envios pendentes ficam em uma outbox transacional separada do cache sujeito à eviction, com cota própria de 64 MiB e limite de 12 MiB por payload. A mensagem otimista e seu pedido serializado entram juntos no banco. Após reinício, a aplicação retoma automaticamente apenas registros que ainda estavam na fila e nunca iniciaram uma chamada remota; estado `attempting` vira `uncertain` e permanece preservado, sem retry automático. A bolha mostra um estado de envio não confirmado com orientação para conferir no Teams antes de tentar novamente, reduzindo o risco de duplicatas.

Depois de conferir o Teams, o menu da mensagem permite remover explicitamente a cópia local de um envio incerto. A confirmação explica que a ação não apaga uma mensagem possivelmente aceita pelo servidor. A mensagem, a entrada da outbox e o ajuste do preview anterior são tratados em uma transação; o preview só é restaurado se esse envio ainda for a última atividade local do chat. O payload não pode voltar a entrar na fila após essa resolução.

Frames realtime de conversa também gravam uma invalidação local antes do ACK do socket. O inbox coalesce a última invalidação por chat. O consumidor remove apenas a marca exata reconciliada, então uma atualização que chega durante o sync continua pendente. Se a fila em memória lotar, o processo cair ou a reconciliação falhar, o startup ou o sweep de background tenta sincronizar aquele chat novamente. A marca não é um replay integral do evento: ela agenda uma leitura autoritativa do histórico remoto.

O `last_read_at` do provedor é persistido no catálogo local e usado para posicionar o divisor “Novas mensagens”. A posição depende do marcador de leitura e de haver contexto anterior carregado; não depende da hora em que uma mensagem chegou ao banco. Marcadores locais avançam quando a conversa é marcada como lida e não são rebaixados por um catálogo remoto mais antigo.

### Limites de consistência

Esta implementação oferece reconciliação incremental e repetida, persistência local antes de publicar updates e recuperação após reinício por invalidações realtime coalescidas. Ela **não comprova sincronização sem perda**: o transporte não fornece um watermark durável comum nem replay confirmado, e a recuperação depende de o serviço aceitar e retornar as mensagens durante o catch-up. A outbox evita perder o payload local e reenvia somente itens que nunca iniciaram uma chamada; um pedido interrompido após começar a chamada remota fica incerto e não é repetido, pois o Graph não oferece uma chave de idempotência documentada para esse envio. A resolução local agora remove a outbox somente após confirmação explícita, mas não consegue determinar se o servidor aceitou o envio; essa checagem continua sendo necessária. Cache evicted depende de o serviço ainda aceitar o cursor; cursor expirado ou remoção no servidor pode impedir recuperar aquele trecho. A validação desta etapa é compilação e revisão estática; o crate não autoriza executar testes sem pedido explícito.

## 14. Snapshot local completo e projeção reativa

O snapshot inicial agora lê, na mesma transação de leitura, todas as conversas visíveis que já estão no banco local, junto das seções, conversa selecionada, janela recente dessa conversa e contagem de não lidas. A primeira página da rede não substitui esse conjunto; ela acrescenta e atualiza linhas conforme a reconciliação termina. O offset de paginação local começa depois do catálogo que já foi carregado, evitando repetir a primeira centena em contas com mais conversas locais. Histórico de mensagens segue paginado e sujeito à eviction.

A quantidade de conversas não limita o trabalho de bootstrap de avatares e presença: a hidratação inicial de fotos continua limitada a 128 identidades e 32 avatares customizados, e a leitura local de presença usa apenas essa seleção. As demais identidades podem ser preenchidas pelos caminhos de visibilidade e realtime. Isso impede que uma lista local grande expanda proporcionalmente a hidratação de estado efêmero.

Transações publicam uma revisão em um `watch` compartilhado depois do `COMMIT` quando houve linhas alteradas; statements em autocommit também publicam após a operação. Leituras que só atualizam metadados LRU são excluídas. A publicação acontece depois de soltar o mutex da conexão, e o `watch` coalesce várias alterações. Páginas gravadas em transações curtas retêm a notificação até persistir também os metadados e o cursor da página, então a UI não observa cada bloco de cinco mensagens como uma atualização independente. Um observador no sweep de background espera 100 ms para agrupar cada lote e então relê do banco a janela recente da conversa ativa e o contador de não lidas. A consulta da janela não toca metadados LRU, portanto a própria projeção não gera outra revisão. Atualizações completas de catálogo, seções, perfil e demais conversas continuam usando seus caminhos de reconciliação e publicação após commit; o observador evita fazer um scan do catálogo inteiro a cada mensagem.

Essa mudança de bootstrap ainda precisa de medição com bancos de 1k, 10k e 100k conversas. O trace anterior mediu 102 conversas, não caracteriza esse novo caminho nem comprova as metas propostas de 200–500 ms. A cota de eviction continua sendo uma estimativa lógica de payload; conteúdo protegido que sobrar em uma página parcialmente evictada permanece contabilizado, mas SQLite ainda não reduz o arquivo em disco e o metadado de cursores evictados ainda não tem compactação própria.
