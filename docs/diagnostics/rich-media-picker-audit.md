# Rich media picker: auditoria e limites da integração

Data da inspeção: 2026-12-18. Escopo: seletor do composer, carregamento de GIFs e figurinhas, persistência de recentes e serialização das mensagens.

## Evidências da engenharia reversa

- REA `inspect_desktop_application` sobre `vendor/rusty-teams-main`: Evidence `ev_7d5291ee04af009a26d82058bc29be8c36116d6c90257888922971f9704c340a`, digest `bb20e0a1d2650cc6338b0582122da00e8138ee07fb81bbc140a7c246900bd284`. A varredura foi parcial e limitada a 256 entradas e 512 bytes de sondagem; não encontrou um binário ou runtime que pudesse analisar. Isso não é evidência de ausência de recursos no código-fonte.
- O diretório fornecido não contém `.git`; não é possível atribuir o snapshot local a um commit. O release upstream `v0.11.0-nightly.202612180829` aponta para `cec46fb`, mas a equivalência entre esse commit e o snapshot vendorizado não foi confirmada.
- A inspeção de código-fonte foi feita diretamente nos arquivos dos forks, sem modificá-los. `vendor/better-teams` tem checkout Git no commit `b186066098960c9cb53ab50ed16e0b8ec1446457` (2026-11-19). `vendor/rusty-teams-main` e `vendor/teams-linux-rs-main` são snapshots dentro deste repositório e não têm metadados Git próprios; nenhum commit específico é atribuído a eles.
- A lista local do fork Rusty Teams contém 404 linhas em `crates/app/assets/stickers.tsv`; a cópia local do catálogo está em `crates/desktop/assets/teams_stickers.tsv`, SHA-256 `a904803566f3e842d81e79d69a1320dddb9163a790f45ee3ec1e0525f0a01b80`.
- O snapshot Rusty Teams também implementa emojis da organização pelo endpoint interno do Teams `api/csa/{region}/api/v1/customemoji/metadata`, armazena chaves no formato `nome;objectId` e serializa o emoji inline com marcação `CustomEmoji` e imagem AMS/hosted. Isso é uma implementação funcional no fork, mas não usa `TeamworkCustomEmoji.Read` nem o endpoint Graph beta; não é a mesma integração solicitada aqui.
- `better-teams` usa Klipy com chave própria para pesquisa de GIFs; `teams-linux-rs-main` contém um catálogo Unicode e abas sem provider funcional de GIF/sticker. O Superior Teams já pesquisa GIFs pela extensão do Teams, portanto a chave pública GIPHY não é necessária para esse fluxo.

| Caminho analisado | Observação relevante |
| --- | --- |
| `crates/app-base/src/stickers.rs` | O fork mantém um catálogo local de IDs, nomes e categorias e compõe URLs `.../stickerassets/{categoria}-250x250/{arquivo}?v=5`. |
| `crates/chatsvc/src/teams_cdn.rs` | Define `statics.teams.cdn.office.net` como host dos assets de figurinhas. |
| `crates/app-base/src/remote_image.rs` | GIFs e figurinhas são links remotos, sem upload dos bytes. A serialização usa `http://schema.skype.com/Giphy` ou `http://schema.skype.com/Sticker`; figurinhas usam 250 × 250. |
| `crates/chatsvc/src/gifs.rs` | Pesquisa GIFs pela extensão privada do Teams em `teams.cloud.microsoft/.../com.microsoft.teamspace.inputextension.giphy/execute`; pesquisa vazia retorna conteúdo em alta e HTTP 403 representa a integração desabilitada. |
| `crates/app-state/src/outgoing.rs` | Coloca o HTML das imagens remotas no corpo da mensagem e preserva o `itemtype`. |

O endpoint do comando de GIF é privado e não documentado como API pública. A implementação o mantém isolado no adaptador existente e apresenta falhas de autorização/rede como erros, sem tratá-las como lista vazia. A inspeção estática do fork não prova que o serviço funcione para todos os tenants.

Um `HEAD` real para o asset `Clippy_HelloThere.gif?v=5` respondeu `200 image/gif` sem Authorization. O cliente usa o carregador de imagem e cache compartilhado do Superior Teams; não envia o token Graph ao CDN. O token de login é usado na chamada autenticada à extensão de GIF, quando necessária.

## Alterações no Superior Teams

- O picker tem quatro abas, busca contextual, descoberta independente de GIFs, pesquisa local de figurinhas, categorias do catálogo, paginação visual, recentes por conta e estados distintos de loading, vazio e erro.
- GIFs e figurinhas usam o modelo de mídia rico, URLs de preview e a infraestrutura de imagem animada/cache existente. Animação do preview é ativada no hover.
- A URL de uma figurinha é aceita somente no host e caminho exatos do CDN, com arquivo e categoria validados. URLs externas ou com porta são descartadas.
- A serialização agora envia os GIFs com `itemtype="http://schema.skype.com/Giphy"` e as figurinhas com `itemtype="http://schema.skype.com/Sticker"`, dimensões 250 × 250. O parser de mensagens também reconhece o caminho de sticker do CDN para renderização após o envio.
- Emoji e figurinha recentes ficam no RocksDB existente e são isolados pela conta autenticada. Nenhuma escrita é feita durante `render()`.
- O catálogo copiado é coberto pela licença MIT distribuída com o fork; a licença foi preservada em `crates/desktop/assets/licenses/rusty-teams-MIT.txt`. Os GIFs/PNGs continuam sendo carregados do CDN, não foram empacotados no app.

## Recursos que continuam limitados

- O picker não usa a API pública GIPHY: a pesquisa atual usa a extensão do Teams, autenticada com a sessão Teams. `better-teams` usa Klipy com chave própria; isso não substitui nem é requisito para o provider que já está conectado no Superior Teams.
- O catálogo local não é um catálogo Graph atualizado por tenant, e os grupos são categorias do fork, não pacotes editáveis do Teams. A criação/edição de packs não está implementada.
- O catálogo de emojis personalizados agora é carregado por `GET /beta/teamwork/messaging/customEmojis`, na categoria Organização do picker. O login pede `TeamworkCustomEmoji.Read` delegado e o token Graph é renovado explicitamente para esse scope; é necessário entrar novamente para consentir. O envio transforma os shortcodes selecionados em marcação inline e bytes em `hostedContents`. A marcação de envio é inferida do formato Teams observado no fork Rusty e ainda precisa de confirmação no tenant real após o novo login.
- A API Graph de custom emojis é beta. A documentação atual confirma `$top`, IDs, `displayName`, `contentBytes` e `contentType`, mas avisa que APIs beta podem mudar e não têm suporte de produção. O catálogo é limitado a 128 emojis/16 MiB por carregamento para manter o uso de memória previsível.
- A tela foi refinada no código, mas não foi possível capturar uma execução atual para comparação visual porque o alvo de testes do app falha ao compilar em um arquivo preexistente de testes GPUI; não há screenshot pós-alteração.

## Validação executada

- `cargo fmt --manifest-path crates/desktop/Cargo.toml --check`: passou.
- Testes Rust isolados do catálogo (`rustc --edition 2024 --test .../sticker_catalog.rs`): 2 passaram.
- `cargo check --manifest-path crates/desktop/Cargo.toml`: bloqueado por 46 erros fora do escopo atual em `application/meeting_call/call/media_results.rs` e `runtime.rs`; nenhum diagnóstico apontou para os módulos do picker alterados nesta tarefa.
- `cargo test --manifest-path crates/desktop/Cargo.toml --bin superior-teams-desktop sticker_catalog`: bloqueado antes da execução dos testes por APIs de teste GPUI não disponíveis (`TestAppContext`, `VisualTestContext` e `gpui::test::run_test`) em `ui/chat/chat_list_item.rs`.
- `git diff --check`: passou. `vendor/rusty-teams-main` permaneceu sem alterações.
- O CDN foi verificado com `HEAD` real: HTTP 200, `image/gif`, sem Authorization. Isso valida a disponibilidade do asset consultado, não a renderização visual dentro da aplicação.

## Fontes consultadas

- [Rusty Teams](https://github.com/danieldaeschle/rusty-teams) e release upstream observado em [v0.11.0-nightly.202612180829](https://github.com/danieldaeschle/rusty-teams/releases/tag/v0.11.0-nightly.202612180829).
- [Microsoft Graph: listar emojis personalizados](https://learn.microsoft.com/en-us/graph/api/teamworkmessaging-list-customemojis?view=graph-rest-beta) e [recurso teamworkCustomEmoji](https://learn.microsoft.com/en-us/graph/api/resources/teamworkcustomemoji?view=graph-rest-beta).
- [Fluxo OAuth 2.0 de authorization code](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-auth-code-flow), que permite pedir consentimento para múltiplos recursos na etapa `/authorize`; os tokens de acesso continuam sendo adquiridos por recurso.
- [GIPHY Developers](https://developers.giphy.com/docs/) e [endpoints de GIFs e stickers](https://developers.giphy.com/docs/api/endpoint/).
- [Unicode Emoji Standard, UTS #51](https://www.unicode.org/reports/tr51/).
- [Microsoft Fluent UI Emoji](https://github.com/microsoft/fluentui-emoji).

## Atualização de custom emojis (2026-12-18)

- A autorização inicial solicita `https://graph.microsoft.com/TeamworkCustomEmoji.Read` além do scope Teams já usado. A renovação de token Graph pede o scope delegado específico; o usuário precisa sair e entrar novamente para concedê-lo. Nenhum token real foi usado ou registrado durante a implementação.
- O catálogo Graph preenche o filtro Organização, pode ser pesquisado pelo nome, insere `:displayName:` no ponto atual do composer e é convertido para `customemoji` inline com `hostedContents` ao enviar. Respostas antigas continuam compatíveis com a propriedade de referência opcional em `MessageBlock::Image`.
- Validação desta atualização: `cargo fmt --manifest-path crates/desktop/Cargo.toml --check` e `git diff --check` passaram. A última execução de `cargo check --manifest-path crates/desktop/Cargo.toml` foi bloqueada por cinco erros preexistentes fora do escopo em `application/meeting_call/remote_video/decoder.rs` (atributos em expressão e campos ausentes em `ScreenAccessUnit`); nenhum diagnóstico apontou para o código de emoji personalizado. A aceitação da permissão e o envio/recebimento real dependem do próximo login e ainda não foram observados no tenant.
