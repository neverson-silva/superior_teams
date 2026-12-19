# Auditoria de Equipes e Canais

## Caminho visível

- A navegação principal abre a página **Equipes e canais**.
- A lista lateral de conversas também projeta os canais em uma seção **Canais**.
- A página dedicada carrega o catálogo autenticado de equipes e canais; a seleção de um canal abre publicações, respostas, arquivos e guias.

## Integrações verificadas no código

| Área | Comportamento atual |
| --- | --- |
| Equipes e canais | Carrega `/me/joinedTeams` e `/teams/{team-id}/channels` pelo Microsoft Graph; segue `@odata.nextLink` com limite e validação de origem. |
| Publicações e respostas | Lê mensagens e respostas do canal e envia novas publicações/respostas pelo Microsoft Graph. |
| Arquivos compartilhados | Carrega a pasta do canal e seus itens pelo Microsoft Graph; mutações de arquivos usam o adaptador existente. |
| Notificações do canal | Lê e grava as preferências individuais do canal pelo serviço remoto usado pelo desktop. |
| Apps e guias | Lê as guias fixadas do canal pelo endpoint v1.0 de tabs, com `TeamsTab.Read.All`; resultados antigos são descartados quando a seleção muda. |

O Microsoft Graph documenta a leitura das guias em `GET /teams/{team-id}/channels/{channel-id}/tabs` e informa que a guia nativa **Files** não aparece nessa resposta. A página mantém Arquivos como área própria. [List tabs in channel](https://learn.microsoft.com/graph/api/channel-list-tabs?view=graph-rest-1.0)

As guias lidas são abertas pelo `webUrl` devolvido pelo serviço. O desktop valida HTTPS, domínio Microsoft Teams e caminho da guia antes de encaminhar a abertura ao sistema. A página do Graph exige `TeamsTab.Read.All` para leitura delegada de contas corporativas. [Permissions and request](https://learn.microsoft.com/graph/api/channel-list-tabs?view=graph-rest-1.0#permissions)

## Limites conhecidos

- Abrir uma guia encaminha o link oficial do canal ao sistema; o conteúdo não é renderizado dentro da página GPUI.
- Adicionar ou remover guias ainda não está conectado ao Graph. A UI não oferece mais controles que só alteravam estado temporário.
- As ações de administração de equipe/canal (criar, renomear, arquivar ou excluir) ainda não estão ligadas a operações remotas. Ao confirmar, a UI informa que nenhuma alteração foi aplicada; os dados carregados do serviço não são modificados localmente.
- O acesso à árvore de canais e às guias depende das permissões delegadas concedidas à conta. Uma falha de autorização é exibida na área correspondente; nenhuma lista de exemplo é usada como substituto.
- Não foi feita uma chamada autenticada ao Microsoft Graph nesta validação. `cargo check` foi executado, mas não concluiu: um erro de tipo na animação PiP de `ui/meeting/meeting_live.rs` interrompe a compilação antes de validar o binário completo. A autorização do tenant e a resposta de uma conta real também permanecem sem validação.
