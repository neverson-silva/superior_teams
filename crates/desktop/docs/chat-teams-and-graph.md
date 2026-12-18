# Chat, Teams e Microsoft Graph

Revisão do fluxo de conversas, atividade, equipes e canais no Superior Teams Desktop. Este documento descreve o código atualmente presente no workspace e os contratos documentados do Microsoft Graph. As páginas oficiais foram abertas e consultadas com Playwright em 2026-12-15; a interface nativa foi percorrida por automação nativa antes da limpeza da sessão.

## Limites da revisão

- O app é nativo GPUI; Playwright serviu para navegar a documentação web do Graph. A navegação da interface nativa usou automação nativa.
- A sessão e o banco locais foram apagados depois da passagem visual. Não foi feito novo login para recriar dados; portanto, as observações visuais anteriores não constituem uma validação da execução atual após a limpeza.
- O workspace já tinha alterações locais em arquivos de Chat e Teams. A revisão preservou essas alterações; este documento é novo.
- A chamada de chat usa endpoints privados do Teams em vários fluxos. Eles não têm o mesmo contrato público estável das páginas do Microsoft Graph e são identificados como privados abaixo.

## Mapa da interface

### Chat

O item Chat da barra lateral abre a lista de conversas. Os filtros são **Não lido**, **Chats** e **Chats de reunião**. A lista também pode conter seções personalizadas, favoritos, conversas, chats de reunião e equipes/canais. Ações de ocultar e silenciar são armazenadas separadamente.

Ao selecionar uma conversa, a área principal mostra o cabeçalho, mensagens, reações e compositor. O cabeçalho pode expor chamada, participantes, busca na conversa e painel de chamadas, conforme o tipo de conversa, autenticação e largura da janela. O código só libera a ação de chamada para chats autenticados que não sejam canais de equipe nem itens locais.

O seletor principal do código mostra **Chat** e **Compartilhado**. A tela de compartilhados lista arquivos da conversa e oferece baixar/abrir. Existe também um ramo visual para **Apps e guias**, com adicionar e desafixar sites; porém, no código revisado, não há um botão no seletor principal que defina `selected_tab = "apps"`. A janela destacada de conversa tem a mesma divergência. A interface observada anteriormente mostrava **Apps** e um botão `+`, então a fonte e o binário/runtime precisam ser alinhados antes de afirmar que esse fluxo está completo.

### Atividade

A atividade é um feed separado do chat. O backend sincroniza a conversa especial `48:notifications` no ChatSvc, lê os horizontes `consumptionhorizon` e `consumptionHorizonBookmark`, e calcula o que ainda conta para o sino. Ao abrir o feed, a implementação tenta selecionar o primeiro item e avançar um horizonte local de visualização.

Há uma falha de navegação na fonte revisada: `AppRoot` sabe tratar `NavigationTarget::Activity`, mas o clique da barra lateral em `AppRailView` só emite navegação para Teams, Calendar e Chat (ou serviços externos). Assim, clicar diretamente no sino pode não abrir Atividade nem selecionar o primeiro item.

### Teams e canais

A página Teams carrega as equipes associadas à conta e os canais de cada equipe. Um canal tem três seções no painel principal:

- **Publicações**: posts e respostas em thread, com composição e reação.
- **Arquivos**: lista de arquivos do canal.
- **Guias**: apps/guias locais do canal.

O catálogo local pode ser exibido antes da atualização remota. Erros ao listar canais são mantidos por equipe, mas um erro ao listar as equipes interrompe a carga do catálogo.

Na passagem nativa anterior, abrir Teams mostrou HTTP 400 no carregamento do catálogo. O código ainda envia parâmetros OData que a documentação atual do Graph não permite para essas operações; detalhes na seção de incompatibilidades.

### Chamadas e reuniões

O cabeçalho de uma conversa pode expor chamada de voz/vídeo e o painel lateral **Chamadas**; o painel tem as seções **Chamadas** e **Agenda do dia**. O fluxo **Reunir agora** usa um endpoint privado do serviço de reuniões do Teams (`beta/me/calendarEvents/privateMeeting/schedulingService/create`). A consulta de metadados de uma reunião por link usa Graph `GET /me/onlineMeetings`. Esse endpoint privado não deve ser descrito como parte do contrato público do Graph.

### Pessoas, fotos e presença

Fotos de perfil são consultadas no Graph e armazenadas em cache local por conta. O app tenta a foto 96×96 e, em caso de 404, tenta a foto original. Presença da própria conta tenta `GET /me/presence` no Graph; para participantes da conversa, o código usa o serviço de presença do Teams, inclusive consulta em lote e assinatura de atualizações. A presença é normalizada e persistida como snapshot local.

Isso explica por que foto e presença podem divergir entre chatlist, cabeçalho e mensagens: os pontos da interface dependem de identidades normalizadas, perfis carregados em momentos diferentes e caches distintos. O avatar mostrado não garante que o snapshot de presença correspondente já chegou.

## Regras de não lidos e badges

O modelo de contagem é por **conversa**, não por mensagem:

1. Chat: uma unidade por ID de conversa elegível com `is_unread=true`.
2. Atividade: uma unidade por item não lido do feed que esteja além do horizonte remoto e do horizonte local.
3. Dock: soma do contador de Chat com o contador de Atividade.

O contador de Chat exclui conversas ocultas localmente ou pelo provedor, conversas silenciadas, canais (`@thread.tacv2`/tipo `channel`), itens internos `48:notifications` e `48:notes`, e tipos diferentes de conversa individual, grupo ou reunião. A consulta usa `COUNT(DISTINCT id)`; não soma mensagens recebidas.

O filtro **Não lido** usa `unread` da conversa e exclui silenciadas. A linha atualmente selecionada é preservada pela projeção da lista, mesmo se deixar de corresponder ao filtro. Ao abrir uma conversa não lida, o app pode marcá-la como lida e recalcular a lista; ela deixa de satisfazer o filtro, mas isso não deveria impedir a área principal de mostrar a conversa selecionada.

O badge do Dock recebe `chat_unread + activity_unread`. A fonte revisada implementa a soma esperada, mas as capturas anteriores do usuário mostraram o número do Dock maior que Chat não lido + Atividade. Como o token e o banco foram removidos antes desta documentação, não houve uma nova sessão autenticada para confirmar o valor em execução. A semântica do código não comprova por si só que a divergência visual foi resolvida.

## Fluxos de dados e APIs

| Fluxo | Implementação atual | Observação do contrato |
| --- | --- | --- |
| Identidade da conta | Graph `GET /me` | Seleciona `id`, nome, e-mail e UPN. |
| Catálogo de conversas | Graph `GET /me/chats` | Usa `$top=50`, `$expand=members,lastMessagePreview` e ordenação descendente por `lastMessagePreview/createdDateTime`; deve seguir `@odata.nextLink`. |
| Mensagens de chat | ChatSvc privado `teams.cloud.microsoft/api/chatsvc/...` | O catálogo Graph é fallback; leitura/hidratação e vários recursos de chat usam o serviço privado do Teams. |
| Seções e pastas de conversa | ChatSvc privado `/api/csa/.../conversationFolders` | Fornece pastas, ordem e categorias que não são substituídas pelo catálogo Graph simples. |
| Atividade | ChatSvc privado, conversa `48:notifications` | Lê mensagens recentes e horizontes; carrega até três páginas de atividade nesta implementação. |
| Equipes associadas | Graph `GET /me/joinedTeams` | A documentação diz que essa operação não aceita parâmetros OData. |
| Canais da equipe | Graph `GET /teams/{team-id}/channels` | A documentação permite `$filter` e `$select`; paginação usa `@odata.nextLink`. |
| Posts de canal | Graph `GET /teams/{team-id}/channels/{channel-id}/messages` | O app pede `$top=50&$expand=replies`; Graph permite até 50 posts por página e expansão de respostas. |
| Criar post/resposta | Graph `POST .../messages` e `POST .../messages/{id}/replies` | O código pede escopo `ChannelMessage.Send`. |
| Foto de participante | Graph `/users/{id}/photos/96x96/$value`, com fallback `/users/{id}/photo/$value` | O resultado é guardado no cache local de avatar. |
| Presença do usuário atual | Graph `GET /me/presence` | Delegated permission documentada: `Presence.Read`. |
| Presença de participantes | Serviço privado do Teams `/v1/presence/getpresence/` e pub/sub | Não é o endpoint Graph usado pela própria conta; depende de token e contrato do Teams. |
| Reuniões | Graph `GET /me/onlineMeetings`; criação de “Reunir agora” pelo serviço privado do Teams | A ação de chamada depende de chat autenticado e não se aplica a canais ou itens locais. |

O token de renovação e o ID associado à sessão ficam no Keychain do macOS, no serviço `com.superiorteams.app.gpui-dev`, com contas `microsoft.refresh-token` e `microsoft.account-id`. Tokens de acesso por recurso são mantidos em memória. O banco local Turso é separado por conta em `~/Library/Application Support/com.superiorteams.app.gpui-dev/account-<sha256-do-id>.db`, com arquivos `-wal` e `-shm`. Apagar esse banco remove a cópia local, não as conversas remotas do Microsoft Teams.

## Incompatibilidades e itens para corrigir

### 1. Catálogo de equipes envia OData não suportado

O código chama `/me/joinedTeams?$select=id,displayName,description,isArchived&$top=100`. A página oficial diz que `joinedTeams` não aceita parâmetros OData. A forma documentada é simplesmente `GET /me/joinedTeams`. Isso explica o HTTP 400 observado ao abrir Teams.

### 2. Lista de canais inclui `$top` não documentado

O código chama `/teams/{id}/channels?$select=id,displayName,membershipType&$top=50`. A documentação para listar canais permite somente `$filter` e `$select`; `$top` deve ser removido. O código já tem uma rotina para seguir `@odata.nextLink` quando recebida.

### 3. Activity não é emitida pelo clique da barra lateral

Incluir `NavigationTarget::Activity` no ramo de navegação de `AppRailView` deve permitir que o handler de `AppRoot` abra o feed, selecione o primeiro item e marque o horizonte local como visto.

### 4. Seletor de Apps não corresponde ao ramo de renderização

O painel de Apps existe no render, mas os botões de seleção do Chat só emitem `chat` e `shared`. A UI/runtime anterior mostrava Apps e `+`; a fonte atual precisa expor essa seleção ou remover o ramo morto. Não validar isso usando uma sessão nova sem autorização para autenticar.

### 5. Badge do Dock precisa ser conferido em sessão autenticada

O código soma contagens distintas de chat e atividade; o usuário reportou que o número ainda era maior. Depois de autenticar novamente, conferir simultaneamente: quantidade de chats elegíveis não lidos, badge da Atividade, badge do ícone Chat e Dock. Registrar os componentes antes de alterar a fórmula.

## Referências Microsoft Graph

- [Visão geral e endpoint REST do Microsoft Graph](https://learn.microsoft.com/en-us/graph/api/overview?view=graph-rest-1.0)
- [Listar chats](https://learn.microsoft.com/en-us/graph/api/chat-list?view=graph-rest-1.0) — permite `$expand`, `$top` (máximo 50), `$filter` e `$orderby`; documenta paginação via `@odata.nextLink`.
- [Listar mensagens de um chat](https://learn.microsoft.com/en-us/graph/api/chat-list-messages?view=graph-rest-1.0) — `$top` máximo 50 e ordenação/filtragem de datas suportadas.
- [Listar membros de um chat](https://learn.microsoft.com/en-us/graph/api/chat-list-members?view=graph-rest-1.0) — referência de permissões para membros.
- [Listar equipes associadas](https://learn.microsoft.com/en-us/graph/api/user-list-joinedteams?view=graph-rest-1.0) — sem suporte atual a parâmetros OData.
- [Listar canais](https://learn.microsoft.com/en-us/graph/api/channel-list?view=graph-rest-1.0) — `$filter` e `$select`.
- [Listar mensagens de canal](https://learn.microsoft.com/en-us/graph/api/channel-list-messages?view=graph-rest-1.0) — `$top` máximo 50; `$expand=replies` pode devolver até 200 respostas antes de `replies@odata.nextLink`.
- [Ler presença](https://learn.microsoft.com/en-us/graph/api/presence-get?view=graph-rest-1.0) — rotas `/me/presence`, `/users/{id}/presence` e permissões.
- [Ler foto de perfil](https://learn.microsoft.com/en-us/graph/api/profilephoto-get?view=graph-rest-1.0)

## Arquivos de referência no workspace

- [Render do Chat](../src/ui/chat/mod.rs)
- [Página Teams e navegação de canais](../src/ui/teams/mod.rs)
- [Catálogo Graph de equipes/canais e posts](../src/infrastructure/remote/teams/graph_catalog.rs)
- [Catálogo Graph de conversas e fallback](../src/infrastructure/remote/teams/catalog.rs)
- [ChatSvc e feed de atividade](../src/infrastructure/remote/teams/activity_feed.rs)
- [Cálculo local dos badges](../src/infrastructure/local/database/conversations.rs)
- [Semântica do badge de atividade](../src/application/activity_badge.rs)
- [Clique da barra lateral](../src/ui/navigation/app_rail.rs)
- [Armazenamento dos tokens](../src/auth.rs)
