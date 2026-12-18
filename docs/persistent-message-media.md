# Persistência de mídias do histórico

Atualizado em 27/11/2026. Validação no macOS 27.2.1, Mac16,1, 24 GiB, APFS.

## Causas e evidências

O caminho anterior montava o balão, esperava o IntersectionObserver e invocava um comando de download. O Rust lia a mensagem para autorizar a referência e buscava os bytes na origem. O React mantinha cópias dos buffers num mapa de 20 MiB e criava uma Blob URL por montagem. Desmontar o balão revogava a URL. Reiniciar o processo descartava todos esses bytes. GIFs de origens públicas também podiam sair diretamente do WebView. O SQLite tinha referências no histórico e uma tabela separada de fotos de perfil, mas nenhum armazenamento de bytes para imagens de mensagens. A hidratação da splash restaurava catálogo, presença, seções e um lote de mensagens.

A inspeção SQLite anterior à migração contou 7.843 mensagens, 1.173 blocos com origem Teams em 82 conversas, 83 blocos públicos e 104 blocos sem referência utilizável. Havia 60 fotos de perfil com dados. Durante o primeiro teste de rede bloqueada, a aplicação tinha dados locais, mas a falha de transporte ao renovar o token virava um erro de sessão expirada. O processo ocultava a janela principal e o histórico. A classificação de falhas foi corrigida e o teste repetido.

### Teams original

REA abriu o executável arm64 em execução em `/Applications/Microsoft Teams.app` com SHA-256 `2ad42f54f8ad88298e8778c0c888cb16a78268411375aa6d834f07282c8078e3`. A observação do PID 57071, janela 18397, retornou a evidência `ev_429c50b0cd093b12a0dc4cdbc9d79058149a91e0578d6e6b46f78232b2612723`. A interface nativa mostrou o chat e a árvore de acessibilidade expôs apenas o invólucro do WebView. A inspeção do perfil do WebView2 confirmou a existência de diretórios IndexedDB e CacheStorage. Nenhum endpoint CDP foi encontrado no processo observado. Esses dados não identificam onde o Teams guarda uma imagem, quais requisições faz ao abrir um chat, nem o comportamento dele offline ou depois de reiniciar. Não foi coletada uma série de tempos de imagem do Teams original. Uma tentativa posterior de pesquisar uma conversa encontrou a janela já em um diálogo de encaminhamento. O texto entrou no campo de destinatários e a automação foi interrompida antes de qualquer envio.

Ferramentas usadas no SuperiorTeams incluem terminal, SQLite em modo somente leitura para o banco real, Rust e Vite, REA e automação da interface nativa do macOS, proxy local de negação de upstream, `lsof`, `ps` e `vmmap`. A tentativa de isolar rede com `sandbox-exec` bloqueou o HTTPS fora da porta local, mas a janela ficou preta. Essa tentativa não conta como aprovação do teste offline.

## Estratégia de armazenamento

O benchmark usou 64 PNGs RGB gerados por tamanho, 512 leituras por alternativa, ordem aleatória determinística e conferência de igualdade dos bytes. Tempos abaixo são p95 de leitura aquecida. O caso arquivo inclui consulta SQLite do índice e leitura do arquivo. O caso Base64 inclui decodificação. As três alternativas usam o mesmo conjunto de amostras.

| Tamanho por imagem | SQLite BLOB | SQLite Base64 | Arquivo com índice SQLite |
| --- | ---: | ---: | ---: |
| 27.817 bytes | 0,009 ms | 0,047 ms | 0,035 ms |
| 307.678 bytes | 0,050 ms | 0,450 ms | 0,050 ms |
| 1.556.458 bytes | 0,353 ms | 2,255 ms | 0,119 ms |

O BLOB binário ficou abaixo do orçamento de 50 ms nos três tamanhos e teve a leitura mais rápida para itens pequenos. Arquivo com índice venceu com imagens maiores. A escolha do BLOB mantém a gravação dos bytes, a associação e a detecção de perda dentro de uma mesma transação, com limpeza referencial e migração únicas. A amostra de 1,56 MB ocupou 99,8 MB em BLOB e 133,0 MB em Base64 para 64 imagens. Fotos de perfil reaproveitam a tabela de miniaturas existente, com orçamento de RAM no renderer. A comparação é local, com cache de filesystem aquecido. Não é uma medida de IPC, decodificação ou primeiro pixel. [Documentação de desempenho de BLOBs do SQLite](https://www.sqlite.org/intern-v-extern-blob.html).

## Arquitetura implementada

| Etapa | Comportamento |
| --- | --- |
| Recebimento | Inserções e alterações do histórico transacional enfileiram referências. Isso cobre a sincronização de históricos paginados, atualizações e recebimento em segundo plano. |
| Migração e backfill | As migrações criam `media_dirty`, `media_refs`, `media_resources` e `media_blobs` e adicionam conteúdo estruturado às respostas de canal. O histórico existente é varrido em páginas de 128 linhas, com cursores persistidos. O trabalho pendente continua após reiniciar. A migração não apaga mensagens e conserva BLOBs das versões intermediárias. |
| Identidade e deduplicação | Referências hospedadas têm identidade composta por conversa, mensagem e ID do conteúdo. URLs AMS usam a identidade do objeto e sua variante. As demais fontes conservam uma identidade derivada da referência aceita pelo provedor. O SHA-256 dos bytes deduplica conteúdos idênticos inclusive quando vieram de referências diferentes. |
| Download | Um worker de mídia por processo baixa recursos pendentes, sem depender de abrir a conversa. A descoberta roda separadamente e o seletor prioriza itens recentes. Há timeout, retry com backoff e espaçamento para rate limiting. Falhas de renovação do token também entram em backoff compartilhado. |
| Resolução | O balão usa uma URL do protocolo local no primeiro render. O protocolo valida a mensagem e a referência no índice, lê o BLOB e confere tamanho e hash. O protocolo nunca chama o provedor. Quando um recurso ausente é gravado, o WebView recebe uma notificação e tenta a cópia local novamente. [Protocolo assíncrono do Tauri](https://docs.rs/tauri/latest/tauri/struct.Builder.html#method.register_asynchronous_uri_scheme_protocol). |
| Splash | Restaura a janela de mensagens, abre o índice prioritário do último chat, hidrata as fotos locais do primeiro lote do catálogo e tenta decodificar até seis imagens existentes dentro de uma espera limitada. O histórico inteiro permanece em disco. Backfill e downloads pendentes continuam após a splash. |
| Atualização | A presença de um BLOB válido exclui a referência da fila. Trocar de chat, remontar o balão e reiniciar não invalidam o BLOB. A alteração real de uma referência reaplica apenas os vínculos daquela mensagem. Corrupção detectada remove o BLOB afetado e volta a enfileirar suas referências. |
| Segurança | A leitura exige o WebView principal, uma sessão local disponível e uma mensagem persistida autorizada. A limpeza de conta elimina os recursos e a época da conta impede que um download anterior à limpeza grave bytes depois dela. Exclusões removem vínculos. O diretório é privado no Unix e o protocolo não expõe caminhos do sistema de arquivos. Downloads usam HTTPS, tipos raster aceitos e limites de tamanho. A nova tabela não guarda tokens. |
| Observabilidade | O diagnóstico mostra acertos persistentes, faltas, corrupção, downloads, deduplicações, retries, bytes, tempos acumulados de leitura e gravação e progresso do backfill. O renderer registra uma janela de 128 medições da montagem ao evento de carregamento da imagem. Esse evento não é uma medição do primeiro pixel na tela. |

## Cobertura

O protocolo atende imagens identificadas no HTML, mensagens individuais e em grupo, posts e respostas de canal, reações personalizadas hospedadas, GIFs e formatos raster suportados. Também extrai URLs reconhecidas em anexos de imagem, miniaturas de metadados, imagens de cards adaptativos e prévias HTML citadas. Encaminhamentos preservam as imagens que chegam como referências reconhecidas no corpo. Fotos de perfil e equipes têm leitura persistente local primeiro. A fila busca fotos de participantes conhecidos no catálogo em segundo plano. Fotos de grupo personalizadas mantêm a persistência existente das miniaturas.

Imagens não identificadas no histórico entram numa tentativa de recuperação pelo GET de mensagem já implementado com Graph. O reparo exige correspondência da mensagem e do texto e o mesmo número de imagens. Ele preenche referências ausentes sem sobrescrever o texto ou as reações. Registros antigos cujos metadados de origem foram descartados dependem dessa leitura autorizada. Um 403 permanece pendente ou indisponível, conforme a origem. Não foi implementada uma resolução genérica de arquivos ou previews de SharePoint sem um endereço de imagem autorizado na mensagem, nem suporte a origens arbitrárias ou cards que buscam imagens por ação externa. Não foram baixados conteúdos sem autorização.

## Resultados de aceitação

| Cenário | Resultado observado |
| --- | --- |
| A · 20 alternâncias | A automação macOS confirmou 20 retornos ao chat alvo entre duas conversas. Em cinco capturas imediatas os controles de imagens já estavam presentes. As demais capturas não confirmaram a imagem naquele instante. A imagem foi confirmada em captura posterior e no teste com rede bloqueada. O teste não estabelece o tempo de primeiro pixel em cada retorno. |
| B · Reinício | Processos distintos do SuperiorTeams reabriram o mesmo SQLite. O BLOB e a imagem local reapareceram a partir do arquivo persistente. O teste automatizado também fechou e reabriu o banco, sem chamar um provedor. |
| C · Offline | Na execução com proxy HTTPS respondendo 503 sem encaminhar uma requisição, a splash se encerrou e dois chats abriram com os históricos locais. Na rodada final surgiram 29 controles de imagem em um chat e 2 no outro. Uma captura anterior sob o mesmo bloqueio confirmou pixels de uma imagem e sua ampliação. O proxy registrou 11 tentativas bloqueadas em 54 segundos na rodada final. O bloqueio foi limitado ao processo de teste, não ao adaptador de rede do computador. |
| D · Conversa nunca aberta | A fixture criou duas conversas e indexou ambas antes de pedir uma imagem. No banco real houve cópias disponíveis em 74 conversas enquanto a automação navegou em duas. Não há prova de que as demais nunca foram abertas desde a instalação. |
| E · Histórico antigo | Sob o bloqueio, foi aberta e ampliada uma imagem de 19/11. O backfill percorreu o histórico local sem corte de idade. |
| F · Rede lenta | Com atraso de 3,5 s no proxy antes de negar HTTPS, a navegação para o segundo chat exibiu imagens persistidas. O teste exerceu atraso e falha do upstream. A largura de banda não foi controlada separadamente. |
| G · URL expirada | A exibição sem upstream foi comprovada para BLOBs existentes. Uma fixture substituiu a assinatura na URL de um mesmo objeto AMS e confirmou que o índice reaproveitou o BLOB sem novo trabalho. A expiração real de uma URL assinada não foi reproduzida no tenant. |
| H · Deduplicação | Uma referência compartilhada por duas conversas gerou um único trabalho e um único BLOB na fixture. O banco real registrou 417 identidades disponíveis e 331 BLOBs. |
| I · Volume e memória | Foram indexadas 7.845 mensagens no banco real. Foram feitas 640 leituras BLOB com hash e validação de tamanho. O processo nativo do teste registrou footprint de 47,7 MiB e pico de 71,1 MiB em `vmmap`. Isso exclui os subprocessos WebKit. Scroll sustentado, milhares de imagens em uma conversa e o pico do WebView não foram medidos. |
| J · Corrupção | A fixture alterou bytes mantendo o tamanho. A verificação detectou o hash incorreto, invalidou só as referências desse BLOB e o recolocou na fila. A nova gravação restaurou a leitura. A ausência do BLOB também foi testada em uma fixture e recolocou apenas aquele recurso na fila. |
| K · Backfill interrompido | A fixture encerrou o banco com trabalho pendente, reabriu, recuperou a mesma chave de trabalho e terminou o cursor. No ambiente real, o SQLite conservou as cópias durante reinicializações do processo de desenvolvimento. |

No recorte final, havia **417 identidades disponíveis em 74 conversas**, **331 BLOBs** com **96.277.195 bytes**, **729 vínculos prontos** e **231 identidades pendentes**. Os dois cursores de descoberta estavam concluídos. Entre os estados registrados havia 20 tentativas com `graph_forbidden`, 24 resultados `auth_required`, 9 origens públicas indisponíveis e 43 falhas de conexão. O recorte inclui tentativas dos testes de bloqueio. Os itens impedidos não são contabilizados como sincronizados.

A consulta final realizou 640 leituras reais e verificou o SHA-256 e o tamanho dos BLOBs. A latência foi **p50 0,012 ms / p95 0,585 ms**. O plano final do SQLite usou as chaves indexadas de mensagens e respostas, sem varrer respostas ao ler imagens de chat. Uma rodada anterior obteve p95 de 0,331 ms com até 6.307.665 bytes por BLOB. Essas medições usaram uma conexão independente ao SQLite e não medem a abertura da conversa, a decodificação ou o primeiro pixel. A meta de 100 ms até primeira imagem ainda não foi comprovada para todo o cenário A. Não há captura individual de HTTP do Teams original.

## Validação automatizada e arquivos

- `npm run build` passou. A suíte Rust completa passou com 66 testes. O teste de preview em grupo passou após alinhar a expectativa ao prefixo de remetente já implementado. Os testes JS complementares apontaram duas divergências em código não alterado nesta correção, uma no separador do preview de mídias e outra no tamanho esperado do badge de presença.
- Serviço, rotas e segurança em [message_media.rs](../src-tauri/src/application/message_media.rs), [auth_service.rs](../src-tauri/src/infrastructure/security/auth_service.rs) e [lib.rs](../src-tauri/src/lib.rs).
- Repositório, migração e testes em [message_media.rs](../src-tauri/src/infrastructure/local/message_media.rs), [message_media_v1.sql](../src-tauri/src/infrastructure/local/message_media_v1.sql), [message_media_v3.sql](../src-tauri/src/infrastructure/local/message_media_v3.sql) e [sqlite.rs](../src-tauri/src/infrastructure/local/sqlite.rs).
- Extração e escopo em [message_content.rs](../src-tauri/src/infrastructure/remote/graph/message_content.rs), [graph.rs](../src-tauri/src/infrastructure/remote/graph.rs), [teams.rs](../src-tauri/src/infrastructure/remote/graph/teams.rs) e [teams_engine.rs](../src-tauri/src/application/teams_engine.rs).
- Interface e hidratação em [message-media.ts](../src/lib/message-media.ts), [MessageContentView.tsx](../src/features/chat/MessageContentView.tsx), [chat-startup-sync.ts](../src/features/chat/chat-startup-sync.ts), [MessageReactions.tsx](../src/components/MessageReactions.tsx), [ChannelConversation.tsx](../src/features/teams/ChannelConversation.tsx), [ChannelThread.tsx](../src/features/teams/ChannelThread.tsx), [profile-photos.ts](../src/lib/profile-photos.ts) e [PerformanceDiagnostics.tsx](../src/components/PerformanceDiagnostics.tsx). Removido o antigo `message-image-cache.ts`.

- Estruturas e contabilização em [message_content.rs](../src-tauri/src/domain/message_content.rs), [message.rs](../src-tauri/src/domain/message.rs), [teams.rs](../src-tauri/src/domain/teams.rs) e [message_cache.rs](../src-tauri/src/application/message_cache.rs). Os comandos de fotos e os antigos pontos de download foram ajustados em [commands/auth.rs](../src-tauri/src/commands/auth.rs), [commands/chat.rs](../src-tauri/src/commands/chat.rs), [commands/teams.rs](../src-tauri/src/commands/teams.rs) e [message_engine.rs](../src-tauri/src/application/message_engine.rs).
