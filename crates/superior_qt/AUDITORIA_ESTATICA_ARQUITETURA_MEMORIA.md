# Auditoria estática da arquitetura e do consumo de memória

**Escopo:** análise somente dos arquivos-fonte em `superior_qt/ui`. Não foram alterados arquivos do aplicativo nem executados app, build, testes ou banco de dados. Observações de execução feitas anteriormente foram excluídas como evidência deste relatório.

## Conclusão executiva

O código não mostra carregamento integral do histórico de mensagens em RAM nos fluxos principais. As mensagens são paginadas, o cache Rust tem orçamento declarado de 32 MiB e a interface mantém uma janela nominal de 500 mensagens do chat ativo.

Os candidatos estáticos mais fortes para picos de memória estão em imagens e na ponte Rust–Qt–QML:

1. **Avatares customizados em Base64:** até 32 fotos por lote, cada uma de até 8 MiB. Se todas atingissem o limite, só o Base64 somaria cerca de **341 MiB**, antes das cópias de JSON, `QString` e QML. É um limite teórico derivado do código, não uma medição de uso normal. [avatars.rs:18](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/avatars.rs:18) [avatars.rs:62](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/avatars.rs:62) [avatars.rs:67](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/avatars.rs:67)

2. **Imagens de mensagens:** os componentes usam `Image`/`AnimatedImage` com cache; GIFs ficam tocando enquanto o delegate existe. O tamanho da caixa visual não limita o tamanho decodificado, e esses componentes não definem `sourceSize`. É um risco a medir, não uma causa comprovada. [MessageImageTile.qml:32](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/chat/MessageImageTile.qml:32) [MessageImageTile.qml:151](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/chat/MessageImageTile.qml:151) [MessageImageTile.qml:162](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/chat/MessageImageTile.qml:162)

3. **Catálogo e perfis na QML:** páginas carregadas da lista de chats permanecem nos models, e atualizações de perfis são mescladas sem remover usuários antigos. Isso faz esses dados crescerem com a navegação. [AppWindow.qml:721](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/AppWindow.qml:721) [AppWindow.qml:265](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/AppWindow.qml:265)

**Não é possível provar estaticamente que esses caminhos causaram a subida de 370 MB para 800 MB.** O código permite identificar riscos e limites, mas não atribuir os 430 MB adicionais a Rust, Qt, WebEngine, imagens, allocator ou memória gráfica.

## Arquitetura atual observada

```mermaid
flowchart TD
    A[main.rs: Tokio e inicialização Qt] --> B[Main.qml: splash]
    B --> C[AppBackend.initialize]
    C --> D[restore_session]
    D --> E[Graph /me]
    E --> F[Abrir Turso da conta]
    F --> G[Conversas locais: página 50]
    F --> H[Mensagens locais: últimas 50]
    G --> I[MessageEngine]
    H --> I

    I --> J[ChatSvc: catálogo remoto]
    I --> K[Calendário local e remoto]
    I --> L[Varredura de chats: até 8 por ciclo]
    I --> M[Trouter: um listener central]
    M --> N[Fila limitada a 256 eventos]
    N --> O[Consumidor sequencial]
    O --> P[sync_chat: páginas remotas e gravação]
    P --> F

    I --> Q[JSON em propriedades QString]
    Q --> R[JSON.parse e ListModels QML]
    R --> S[ChatList: catálogo carregado]
    R --> T[Chat ativo: janela de mensagens]
```

### Fluxo de inicialização

`main.rs` cria o runtime Tokio, inicializa Qt WebEngine e só então cria a aplicação Qt. O splash chama `AppBackend.initialize()`; a janela principal só é criada após `startupReady`. [main.rs:58](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/main.rs:58) [Main.qml:90](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/Main.qml:90) [Main.qml:123](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/Main.qml:123)

A restauração local **não começa pelo banco**: `bootstrap_local()` aguarda Graph `/me` para obter a identidade usada para abrir o banco daquela conta. Depois lê até 50 conversas e as últimas 50 mensagens do chat selecionado. Portanto, sem a chamada remota de identidade, o caminho não consegue chegar ao snapshot local. [catalog.rs:6](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/catalog.rs:6) [catalog.rs:19](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/catalog.rs:19) [catalog.rs:23](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/catalog.rs:23)

Depois, a atualização remota do catálogo usa ChatSvc e tem prazo de até 45 segundos. O listener real-time pode esperar até 12 segundos pela conexão, e a carga inicial do calendário pode esperar até 12 segundos antes de liberar a interface. Esses são pontos de latência do startup; não demonstram consumo de memória. [app_backend.rs:41](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend.rs:41) [app_backend.rs:697](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend.rs:697) [app_backend.rs:43](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend.rs:43) [app_backend.rs:1364](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend.rs:1364)

O comentário de `bootstrap_local()` diz que a identidade e o snapshot local são carregados antes de qualquer atualização remota, mas a implementação consulta Graph antes de abrir o banco. Esse comentário não corresponde à ordem real. [catalog.rs:4](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/catalog.rs:4) [catalog.rs:7](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/catalog.rs:7)

### Responsabilidades por área

| Área | Implementação encontrada |
|---|---|
| Autenticação e sessão | `backend_auth.rs`, `auth.rs`; a sessão restaurada verifica a credencial de refresh e obtém tokens conforme os serviços precisam. [backend_auth.rs:57](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend_parts/backend_auth.rs:57) [auth.rs:160](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/auth.rs:160) |
| Conversas, grupos, silenciamento, pins e seções | `message_engine/conversation_actions.rs`, `database/chat_sections.rs`, `qml/chat/ChatList.qml`. |
| Mensagens, envio, edição e reações | `message_engine/sync.rs`, `sending.rs`, `message_mutations.rs`, persistência em `database/messages.rs`. |
| Presença e fotos | `teams_presence.rs`, `teams/avatars.rs`, `database/presence.rs` e `database/profile.rs`. |
| Eventos real-time | Um listener Trouter é iniciado para a conta; o consumidor fica em `app_backend.rs`. [app_backend.rs:1071](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend.rs:1071) |
| Calendário | `teams/calendar.rs` e `database/calendar.rs`; há cache local por intervalo. |
| Mídia | `teams/message_media.rs`, `MessageImageTile.qml`; cache em disco de mídia tem limite declarado de 128 MiB. [message_media.rs:288](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/message_media.rs:288) |
| Código nativo | Há arquivos C++ para áudio, vídeo, highlighter e inicialização do WebEngine; não encontrei arquivos `.c`, `.m` ou `.mm` em `src`. |

## Fatos sobre mensagens e sincronização

### O histórico não é materializado por inteiro nos caminhos principais

- O tamanho de página é 50 e cada sincronização segue no máximo cinco páginas anteriores além da página inicial. Assim, uma execução pode examinar até cerca de 300 registros remotos antes de parar, não o histórico inteiro. Cada página é persistida antes da próxima requisição. [message_engine.rs:31](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/application/message_engine.rs:31) [sync.rs:105](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/application/message_engine/sync.rs:105)
- As consultas de mensagens recentes, antigas e novas têm limite máximo 100 e ordenação por `(created_at, id)`. O índice declarado acompanha a ordenação por chat. [messages.rs:393](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/messages.rs:393) [messages.rs:444](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/messages.rs:444) [core.rs:68](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/core.rs:68)
- `MessageLru` tem orçamento declarado de 32 MiB e eviction LRU. É um orçamento estimado pelo código, não uma garantia de RSS do processo. [message_cache.rs:8](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/application/message_cache.rs:8) [message_cache.rs:95](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/application/message_cache.rs:95)
- A QML mantém um único model principal para o chat ativo e tenta limitá-lo a 500 linhas. A janela pode passar desse número se todos os itens candidatos forem pins. [AppWindow.qml:61](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/AppWindow.qml:61) [AppWindow.qml:1054](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/AppWindow.qml:1054)

### A sincronização não é uma reconciliação incremental global

O código usa a página recente do ChatSvc e o cursor `backwardLink`. Apesar de o schema ter campos `delta_checkpoint_at` e `delta_next_link`, o caminho de persistência limpa `delta_next_link`; não encontrei uso desses campos como checkpoint incremental. [chat_service.rs:263](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/chat_service.rs:263) [conversations.rs:223](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/conversations.rs:223) [core.rs:70](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/core.rs:70)

Consequência: o código não comprova que todas as mudanças acumuladas em 1, 7 ou 30 dias serão reconciliadas no startup. O limite de cinco páginas pode não alcançar o último registro previamente conhecido; o cursor restante permite buscar histórico por páginas, mas a varredura em segundo plano processa até oito chats por ciclo de 120 segundos, com continuação após intervalo de 10 segundos quando há mais trabalho. Não há garantia estática de prazo para concluir catch-up de uma conta grande. [chat_sync_service.rs:12](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/application/chat_sync_service.rs:12) [chat_sync_service.rs:18](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/application/chat_sync_service.rs:18) [chat_sync_service.rs:110](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/application/chat_sync_service.rs:110)

### Trabalho repetido ao selecionar o primeiro chat

`bootstrap_local()` já lê as últimas 50 mensagens, mas `AppWindow.qml` começa com `backendSelectedChatId` vazio. Ao aplicar as conversas, a QML seleciona o chat e chama `select_chat()`. Esse método lê a página local e depois chama `sync_chat()` forçado. Portanto há uma segunda leitura local e uma sincronização remota adicional do chat inicial; o sweep de background também dá prioridade ao chat selecionado. [AppWindow.qml:55](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/AppWindow.qml:55) [AppWindow.qml:651](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/AppWindow.qml:651) [backend_chats.rs:129](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend_parts/backend_chats.rs:129) [backend_chats.rs:143](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend_parts/backend_chats.rs:143)

A geração de seleção impede que uma resposta antiga atualize a interface, mas a task de `select_chat()` continua executando até a operação terminar. Trocas rápidas de chat podem deixar operações de rede e banco desnecessárias em andamento. [backend_chats.rs:95](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend_parts/backend_chats.rs:95) [backend_chats.rs:107](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend_parts/backend_chats.rs:107)

## Achados de memória e CPU

### 1. Fotos e imagens: maior risco estático para picos de RAM

`chat_custom_avatar_photos()` aceita até 32 imagens de até 8 MiB cada e converte cada resultado para data URL Base64. O JSON é enviado para uma propriedade `QString`; a QML o interpreta em um mapa JavaScript. Os dados também podem estar no cache de fotos do banco local. Essas representações podem coexistir durante atualização. [avatars.rs:7](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/avatars.rs:7) [app_backend.rs:793](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend.rs:793) [AppWindow.qml:324](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/AppWindow.qml:324)

Fotos de perfil do Graph têm limite de 1,4 MB, mas o código só verifica o tamanho **depois** de `response.bytes()`, então a resposta inteira já foi alocada antes de ser descartada. [teams/mod.rs:65](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/mod.rs:65) [avatars.rs:657](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams/avatars.rs:657)

As imagens de chat na lista definem `sourceSize`; os tiles de imagens de mensagens não o fazem. No tile, `sizeFor()` limita dimensões de layout, não o tamanho de decodificação. [ChatListItem.qml:185](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/chat/ChatListItem.qml:185) [MessageImageTile.qml:41](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/chat/MessageImageTile.qml:41) [MessageImageTile.qml:157](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/chat/MessageImageTile.qml:157)

**Recomendação:** manter imagens binárias/cacheadas em disco, carregar a versão necessária à resolução visual, aplicar limite em bytes ao cache e enviar para a QML apenas fotos necessárias à viewport. Ao baixar, impor limite durante a leitura do corpo, e não só após buffer completo.

### 2. Model de chats e perfis cresce com páginas visitadas

A lista de conversas é paginada, mas `appendBackendConversations()` acrescenta as páginas ao `ListModel` sem eviction. `ChatList.qml` cria outro `ListModel` (`displayRows`) contendo uma projeção das linhas carregadas. O `ListView` reutiliza delegates e mantém cache de 480 pixels; isso reduz elementos visuais, não remove as linhas dos models. [AppWindow.qml:721](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/AppWindow.qml:721) [ChatList.qml:39](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/chat/ChatList.qml:39) [ChatList.qml:263](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/chat/ChatList.qml:263)

`chatProfiles` é mesclado com atualizações recebidas, preservando fotos e presença anteriores sem remover perfis fora do conjunto atual. O banco também não define quota geral para `profile_photos`; há exclusão ao trocar conta e quando uma referência de avatar muda, mas não encontrei eviction geral. [AppWindow.qml:265](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/AppWindow.qml:265) [profile.rs:207](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/profile.rs:207) [conversations.rs:416](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/conversations.rs:416)

**Recomendação:** manter no model apenas a janela de chats necessária à lista; recuperar páginas antigas do banco ao navegar. Aplicar eviction por bytes e por referências de tela aos perfis e fotos.

### 3. A ponte Rust–Qt–QML duplica dados temporariamente

O bridge expõe snapshots JSON em `QString`, incluindo conversas, mensagens, fotos e presença. A QML chama `JSON.parse()` e cria seus próprios `ListModel`s. Para mensagens, o caminho pode manter em sequência o JSON remoto, objetos Rust, cópias para o cache e persistência, JSON serializado, `QString` e linhas QML. [app_backend.rs:185](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend.rs:185) [app_backend.rs:425](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend.rs:425) [sync.rs:85](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/application/message_engine/sync.rs:85) [sync.rs:100](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/application/message_engine/sync.rs:100) [AppWindow.qml:775](/Users/neverson/myspace/superior_teams/superior_qt/ui/qml/AppWindow.qml:775)

Isso não significa que todo o histórico fique duplicado. As páginas são limitadas; significa que há cópias transitórias e snapshots completos da janela atual. **Recomendação:** propagar mudanças granulares identificadas por ID para o model Qt, em vez de serializar e analisar snapshots inteiros a cada atualização.

### 4. Real-time: fila limitada, mas sincronização cara por evento

O transporte é um listener Trouter central com fila de 256 eventos. Se a fila enche, eventos de mensagens podem ser descartados e acionam recuperação; eventos temporários de presença/digitação podem ser descartados. [teams_realtime.rs:41](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams_realtime.rs:41) [teams_realtime.rs:55](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams_realtime.rs:55) [teams_realtime.rs:78](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams_realtime.rs:78)

O evento de mensagem carrega uma invalidação compacta, não o conteúdo completo. Porém o consumidor processa eventos sequencialmente e `sync_realtime_chat()` chama `sync_chat()`; uma notificação pode disparar a página recente e até cinco páginas anteriores. Isso é trabalho de rede, CPU e materialização desnecessária quando eventos repetidos chegam para o mesmo chat. [teams_realtime.rs:701](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams_realtime.rs:701) [app_backend.rs:1594](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend.rs:1594) [realtime_chat_sync.rs:29](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/application/realtime_chat_sync.rs:29)

O filtro do consumidor aceita `new_message`, `message_update`, `thread_update` e `pins_changed`; o parser também classifica `read_receipt` e `thread_activity`, mas esses tipos não passam por esse caminho. Isso é um achado de cobertura real-time a revisar, não prova de que não haja outro fluxo para eles. [app_backend.rs:1853](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/app_backend.rs:1853) [teams_realtime.rs:681](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/remote/teams_realtime.rs:681)

**Recomendação:** agrupar invalidações por chat e sincronizar uma vez por janela curta; manter a persistência antes da publicação à interface. Confirmar, com evidência do protocolo usado, como recuperar eventos perdidos e mudanças antigas sem inventar cursor global.

### 5. Turso e consultas

O projeto fixa `turso = 0.8.4`, abre banco local embutido e declara `experimental_index_method(true)`. O código define `synchronous=NORMAL`, `foreign_keys=ON` e `fts_merge_threshold`; não configura explicitamente `cache_size` ou `journal_mode`. Não infiro defaults do engine. [Cargo.toml:32](/Users/neverson/myspace/superior_teams/superior_qt/ui/Cargo.toml:32) [turso_adapter.rs:109](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/turso_adapter.rs:109) [core.rs:29](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/core.rs:29)

O adaptador drena `query_map()` para um `Vec`. As consultas de páginas principais têm `LIMIT`, mas a materialização acompanha o limite da consulta. O banco usa uma única conexão protegida por mutex, e cada operação passa por `spawn_blocking`; leituras e escritas ficam serializadas por esse lock. [turso_adapter.rs:247](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/turso_adapter.rs:247) [database.rs:45](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database.rs:45) [core.rs:425](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/core.rs:425)

Há dois pontos de custo:

- `list_conversations_page()` usa `OFFSET` e chama `merge_conversation_preview()` para cada linha. Essa função executa consultas adicionais por conversa, um padrão N+1 limitado pelo tamanho da página. [conversations.rs:4](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/conversations.rs:4) [conversations.rs:26](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/conversations.rs:26) [database.rs:343](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database.rs:343)
- A busca dentro de um chat usa `instr()` em corpos e JSON, com limite 250 e `OFFSET`; a busca global usa FTS. A busca em chat pode examinar muitas linhas. [search.rs:18](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/search.rs:18) [search.rs:32](/Users/neverson/myspace/superior_teams/superior_qt/ui/src/infrastructure/local/database/search.rs:32)

O schema não declara um índice composto correspondente à ordenação da lista de conversas por atividade. Isso é uma hipótese de custo de sort/scan; sem `EXPLAIN QUERY PLAN` compatível com Turso, não afirmo o plano executado nem um full scan.

## Arquitetura recomendada

A direção adequada ao código existente é deixar o banco como fonte de verdade, publicar mudanças depois do commit e manter limites explícitos para models e caches:

```mermaid
flowchart TD
    A[Identidade local da conta] --> B[Abrir Turso e recuperar sessão]
    B --> C[Projeção local da lista de chats]
    B --> D[Página local do chat ativo]
    C --> E[Model Qt de chats]
    D --> F[Model Qt de mensagens: janela limitada]
    E --> G[QML]
    F --> G

    H[ChatSvc e Graph] --> I[Sync paginada com concorrência limitada]
    J[Trouter central] --> K[Coalescer eventos por chat]
    I --> L[Worker de persistência]
    K --> L
    L --> M[(Turso)]
    M --> N[Consulta/projeção atualizada]
    N --> E
    N --> F

    O[Presença e digitação] --> G
    P[Avatares e imagens sob demanda] --> Q[Cache em disco com limite em bytes]
    Q --> G
```

Mudanças arquiteturais a avaliar, sem sacrificar funcionalidades:

- Abrir o banco local a partir da identidade de conta já persistida localmente, sem depender de `/me` para exibir o cache.
- Usar a lista local imediatamente e deixar catálogo, calendário e reconciliação remota em segundo plano.
- Manter uma página inicial de 50 mensagens e avaliar uma janela deslizante com limite de aproximadamente 200; recuperar páginas descartadas do banco.
- Coalescer eventos repetidos por chat antes de chamar o remoto.
- Atualizar projeção de chat e mensagem na mesma transação onde aplicável.
- Substituir snapshots JSON repetidos por alterações de linhas no model Qt.
- Dar orçamento em bytes para imagens, fotos e perfis, com carregamento sob demanda e resolução apropriada.
- Fazer busca por mensagens com paginação por cursor quando a ordenação e os índices reais permitirem.

## Matriz de profiling

Os cenários pedidos permanecem **pendentes** porque esta etapa foi delimitada à análise estática. Não há resultados de RAM, CPU, latência, query plan ou GPU.

| Cenário | Estado | Métricas necessárias |
|---|---|---|
| Startup com banco vazio e populado | Pendente | RAM, CPU, tempo até primeira janela, chamadas remotas |
| Ocioso por 30 minutos | Pendente | RAM estabilizada, CPU, tasks e timers ativos |
| Abrir 100 chats consecutivos | Pendente | Crescimento de RAM, requests cancelados, operações pendentes |
| Rolar 10.000 mensagens | Pendente | RAM, quantidade no model, latência e posição do scroll |
| Receber 10.000 eventos real-time | Pendente | RAM, CPU, fila, eventos descartados e sincronizações executadas |
| Reconectar após 1, 7 e 30 dias offline | Pendente | Chats alcançados, páginas, mensagens reconciliadas, tempo |
| Alternar chats rapidamente | Pendente | RAM, tasks atrasadas, publicação de resposta antiga |
| Receber mensagens em chats fechados | Pendente | Memória do cache, páginas baixadas, CPU e DB writes |
| Abrir chats com imagens e GIFs | Pendente | Heap, memória gráfica, decodificações e animações ativas |
| Minimizar e restaurar | Pendente | RAM antes/depois, memória gráfica e CPU |

## Prioridade estática

1. Quantificar e limitar por bytes os caminhos de avatares Base64 e imagens decodificadas.
2. Eliminar o sync forçado duplicado ao selecionar o chat inicial e cancelar seleção antiga.
3. Evitar que catálogo e mapas de perfis acumulados permaneçam sem limite em QML.
4. Coalescer eventos real-time antes de sincronizar páginas.
5. Reduzir o padrão N+1 e verificar índices/planos no engine real do Turso.

Esses achados indicam onde a arquitetura pode desperdiçar memória e CPU, mas a causa exata dos 800 MB continua sem comprovação enquanto a análise permanecer exclusivamente estática.
