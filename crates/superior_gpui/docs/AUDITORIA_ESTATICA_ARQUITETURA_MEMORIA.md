# Auditoria estática de arquitetura e memória — GPUI

**Data:** 9 de dezembro de 2026

**Escopo:** `crates/superior_gpui`, com leitura estática do código Rust.

**Execução:** nenhuma janela foi aberta; não foram executados build, testes ou profiling nesta auditoria.

## Conclusão

A aplicação mantém uma arquitetura Rust com GPUI para a interface, Tokio para tarefas assíncronas e `MessageEngine`/Turso para sincronização e persistência. A interface recebe projeções de estado por `AppBackend` e atualiza entidades GPUI; a conversão de anexos e quadros de reunião produz `RenderImage` consumidos pelas views.

Há limites explícitos úteis: o cache LRU de mensagens tem orçamento padrão de 32 MiB; a reconciliação de chats processa lotes de até oito; imagens remotas de mensagens são lidas em blocos com limite de 8 MiB; e o cache local dessas imagens é podado para 128 MiB. Esses limites são locais a cada caminho, não um orçamento de memória do processo.

Os riscos estáticos mais fortes são retenção de mensagens históricas carregadas em `ChatView`, buffers de PDF/GIF mantidos após fechar a visualização, decodificação integral de arquivos de áudio/vídeo enquanto abertos, caches de perfis e snapshots de conversas sem limite em bytes e cópias transitórias de strings JSON durante a projeção. Isso identifica caminhos que podem crescer; não demonstra um consumo específico de RAM em execução.

## Fluxo da aplicação

```mermaid
flowchart TD
    A[SuperiorTeamsApp.run] --> B[Runtime Tokio multithread]
    A --> C[GPUI Application e janela]
    C --> D[AppRoot e entidades de UI]
    D --> E[AppBackend: estado Rust]
    E --> F[StartupData e serviços remotos]
    E --> G[MessageEngine]
    G --> H[(Turso local)]
    F --> G
    E --> I[Snapshots JSON e imagens Arc]
    I --> J[BackendSnapshot e projeções]
    J --> D
    K[Eventos de chat em tempo real] --> G
    L[Arquivos de mídia locais] --> M[Decodificação em background]
    M --> N[RenderImage]
    N --> O[Views GPUI]
    P[Quadro de reunião mais recente] --> Q[Conversão I420 para RGBA]
    Q --> O
```

`SuperiorTeamsApp::run` cria o runtime Tokio multithread, inicializa o handle usado pelo backend e executa `Application::run`; ao sair do loop da aplicação, descarta o runtime. [runner.rs:7](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/runner.rs:7)

`AppBackendRust` mantém strings JSON para conversas, mensagens, perfis, calendário e reuniões, além de imagens compartilhadas por `Arc`. Também mantém referências ao banco e ao `MessageEngine`. [app_backend.rs:158](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/app_backend.rs:158) [app_backend.rs:219](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/app_backend.rs:219)

`AppRoot` é dono das entidades de tela e dos caches de projeção. `backend_snapshot()` clona strings do estado Rust; `sync_backend()` compara snapshots, transforma JSON em modelos e envia os dados às entidades GPUI. O timer de chat visível solicita sincronização a cada dez segundos enquanto a tela principal e a página de chat estão ativas. [root.rs:225](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root.rs:225) [backend_sync.rs:4](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/backend_sync.rs:4) [backend_sync.rs:63](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/backend_sync.rs:63)

O fluxo de chat persiste e consulta dados pelo `MessageEngine`; a reconciliação em background limita cada varredura a oito chats, e as páginas de catálogo são limitadas a 50 itens por página. [chat_sync_service.rs:12](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/application/chat_sync_service.rs:12) [mod.rs:60](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/infrastructure/remote/teams/mod.rs:60)

## Achados estáticos

### 1. O histórico de mensagens em memória cresce além da janela visível

`ChatView` limita a lista `messages` a 500 itens quando páginas antigas ou novas são anexadas. Ao mesmo tempo, `merge_search_history()` copia cada mensagem carregada para `search_history: HashMap<String, Vec<ChatMessage>>`, organizada por conversa e sem limite global de mensagens ou bytes. A leitura das páginas antigas e novas também adiciona cada mensagem a esse histórico. Assim, o limite de 500 controla a janela exibida, mas não limita o histórico auxiliar acumulado ao navegar por várias páginas ou conversas. [mod.rs:716](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/mod.rs:716) [mod.rs:841](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/mod.rs:841) [mod.rs:1857](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/mod.rs:1857) [mod.rs:2244](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/mod.rs:2244)

O mapa tem remoções pontuais quando o histórico de uma conversa é limpo, mas não encontrei poda por idade, contagem ou bytes. O custo depende do volume e do tamanho das mensagens carregadas durante a sessão.

**Recomendação:** definir orçamento por bytes e estratégia de retenção para `search_history`; manter no cache apenas a faixa útil à busca e recuperar mensagens adicionais da persistência quando necessário.

### 2. Snapshots de conversas destacadas permanecem depois que a janela fecha

`AppRoot` guarda snapshots de mensagens em `detached_chat_messages`. Ao receber `MessagesChanged`, insere uma cópia do snapshot. Ao receber `ClosedForChat`, remove a janela de `detached_chat_windows`, mas não remove a entrada correspondente de `detached_chat_messages`. O mapa é consultado ao reabrir a conversa e não tem limite de bytes nem limpeza por quantidade de conversas. [root.rs:259](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root.rs:259) [chat.rs:577](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/chat.rs:577) [chat.rs:589](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/chat.rs:589)

Esses snapshots podem coexistir com `ChatView.search_history` e com a lista de mensagens da janela destacada, mantendo cópias de modelos de mensagem.

**Recomendação:** liberar o snapshot ao fechar a janela ou substituí-lo por uma referência paginada à persistência; se a reabertura instantânea exigir cache, aplicar limite e política explícitos.

### 3. O preview de PDF e GIF retém todos os buffers depois de fechar

O diálogo de preview é criado como uma entidade de longa duração dentro de `AppRoot`. `render_pdf_pages()` lê o arquivo inteiro e monta um `Vec<PdfPage>` com todas as páginas renderizadas. Cada página tem o maior lado limitado a aproximadamente 1800 pixels, mas não há limite para número de páginas ou total de pixels renderizados. [root.rs:230](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root.rs:230) [root.rs:480](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root.rs:480) [message_attachment_preview_dialog.rs:2218](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:2218)

`decode_gif_frames()` coleta todos os quadros e cria um `RenderImage` para cada um, sem limite de quadros, dimensões ou bytes totais. [message_attachment_preview_dialog.rs:2943](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:2943)

Ao fechar, `finish_close()` invalida tarefas, interrompe áudio e limpa os quadros de vídeo, mas não limpa `pdf_pages` nem `gif_frames`. Esses vetores são limpos quando outra visualização é aberta; até lá, os buffers continuam referenciados pela entidade persistente. [message_attachment_preview_dialog.rs:426](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:426) [message_attachment_preview_dialog.rs:290](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:290)

**Recomendação:** liberar as páginas e quadros ao concluir o fechamento; usar decodificação sob demanda ou por páginas/quadros e aplicar orçamento total de pixels ou bytes por preview.

### 4. Áudio e vídeo são decodificados integralmente sem teto explícito

`decode_audio_file()` acumula amostras de áudio em um `Vec<f32>` até o fim da faixa. O player mantém essas amostras em `Arc<[f32]>`. O caminho de vídeo percorre as amostras do MP4 e acumula todos os quadros decodificados em `Vec<VideoFrame>`; os timestamps também são guardados em outro vetor. Não encontrei limite por duração, quantidade de quadros, resolução total ou bytes decodificados. [message_attachment_preview_dialog.rs:129](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:129) [message_attachment_preview_dialog.rs:2275](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:2275) [message_attachment_preview_dialog.rs:2337](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:2337) [message_attachment_preview_dialog.rs:2776](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:2776)

Os resultados ficam retidos durante a visualização. O fechamento limpa os quadros de vídeo e remove o player de áudio, portanto o risco é principalmente pico de memória e consumo enquanto o arquivo está aberto. [message_attachment_preview_dialog.rs:350](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:350) [message_attachment_preview_dialog.rs:444](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:444)

**Recomendação:** limitar duração, resolução e bytes decodificados; decodificar vídeo em janela próxima ao quadro atual e áudio em blocos para reprodução progressiva.

### 5. Cache de perfis cresce durante a sessão e é serializado novamente

`chat_profile_cache` faz merge das respostas de perfis e presença por identificador. O merge preserva campos anteriores e insere cada atualização no `HashMap`; o cache só é limpo quando o estado deixa de estar autenticado. Não encontrei limite de tamanho ou remoção de usuários fora do conjunto ativo. [backend_sync.rs:388](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/backend_sync.rs:388) [projection_chat.rs:294](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/projection_chat.rs:294)

No ciclo de projeção, o mapa completo é serializado para JSON e analisado novamente em `serde_json::Value`. As fotos de perfil podem estar representadas como strings Base64, aumentando o peso retido e o custo de cópias. [backend_sync.rs:404](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/backend_sync.rs:404) [avatars.rs:638](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/infrastructure/remote/teams/avatars.rs:638)

**Recomendação:** limitar o cache ao conjunto visível/recente ou impor orçamento por bytes, mantendo fotos em cache compartilhado com eviction. Evitar serializar e analisar o mapa inteiro para obter a projeção.

### 6. A projeção cria cópias transitórias de snapshots JSON e modelos

`backend_snapshot()` clona várias strings JSON do estado do backend. `sync_backend()` também conserva strings anteriores em `last_*_json`, analisa os snapshots em valores e vetores de modelos, cria JSON combinado para catálogo e perfis e envia cópias de mensagens às entidades. Esse caminho pode elevar o pico de memória quando as conversas, mensagens ou perfis são grandes; não prova retenção permanente de todas essas cópias. [backend_sync.rs:63](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/backend_sync.rs:63) [backend_sync.rs:132](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/backend_sync.rs:132) [backend_sync.rs:366](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/backend_sync.rs:366) [backend_sync.rs:562](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/backend_sync.rs:562)

**Recomendação:** medir o pico com catálogo e mensagens grandes; se confirmado, substituir snapshots completos por projeções tipadas e atualizações incrementais identificadas por ID.

### 7. Limite de foto de perfil é conferido depois de ler o corpo

`graph_photo_data_url()` chama `response.bytes()` antes de conferir `PROFILE_PHOTO_LIMIT` (1.400.000 bytes). Assim, a aplicação pode alocar a resposta inteira antes de rejeitar um corpo acima do limite; ao aceitar, ainda cria a representação Base64. Em contraste, a leitura de imagens de mensagens verifica o tamanho declarado e rejeita excesso durante a leitura por blocos. [avatars.rs:638](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/infrastructure/remote/teams/avatars.rs:638) [mod.rs:65](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/infrastructure/remote/teams/mod.rs:65) [message_media.rs:504](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/infrastructure/remote/teams/message_media.rs:504)

**Recomendação:** aplicar limite ao tamanho declarado e fazer leitura incremental com teto, como no caminho de imagens de mensagens.

### 8. Conversas carregadas por paginação se acumulam no catálogo da sessão

`ChatView` mantém `conversation_catalog` e acrescenta páginas recebidas sem descartar as anteriores. `AppRoot` também conserva linhas de catálogo e atualizações em mapas para compor a lista. Não encontrei limite total de conversas carregadas em memória. Esse comportamento mantém a lista já percorrida disponível e pode ser deliberado, mas seu custo escala com a quantidade de chats, metadados de membros e dados de perfil. [mod.rs:1272](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/mod.rs:1272) [mod.rs:1290](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/mod.rs:1290) [backend_sync.rs:343](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/backend_sync.rs:343) [projection_chat.rs:69](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root/projection_chat.rs:69)

**Recomendação:** manter um catálogo paginado limitado na interface e buscar novamente páginas antigas sob demanda, ou medir e estabelecer um teto proporcional ao tamanho real dos modelos.

### 9. Conversão de vídeo de reunião mantém apenas o quadro mais recente, mas sem limite de pixels

O canal de vídeo da reunião é `watch`, que mantém o quadro mais recente, e a fila de atualizações tem capacidade 64. Isso limita o acúmulo de quadros na passagem assíncrona. A conversão I420 cria um buffer BGRA de quatro bytes por pixel e não impõe limite próprio de largura, altura ou pixels; durante a conversão, os planos de origem e a imagem de saída coexistem. [meeting_call.rs:87](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/application/meeting_call.rs:87) [meeting_call.rs:106](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/application/meeting_call.rs:106) [root.rs:338](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/app/root.rs:338) [backend_calendar.rs:506](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/app_backend_parts/backend_calendar.rs:506)

**Recomendação:** validar um teto de pixels antes de alocar o buffer de saída e medir o pico com resoluções suportadas.

## Controles existentes

- `MessageLru` tem orçamento padrão de 32 MiB e estima o tamanho de cada mensagem a partir de capacidades de strings, vetores e valores JSON. O valor é uma estimativa do cache; clones entregues à interface, `search_history`, snapshots destacados e buffers de imagens não entram nesse orçamento. [message_cache.rs:8](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/application/message_cache.rs:8) [message_cache.rs:58](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/application/message_cache.rs:58) [message_cache.rs:144](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/application/message_cache.rs:144) [message_cache.rs:216](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/application/message_cache.rs:216)
- Imagens de mensagens remotas são limitadas a 8 MiB durante a leitura em blocos. [mod.rs:73](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/infrastructure/remote/teams/mod.rs:73) [message_media.rs:546](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/infrastructure/remote/teams/message_media.rs:546)
- O cache em disco de imagens de mensagens é podado para 128 MiB, removendo os arquivos mais antigos primeiro. [message_media.rs:289](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/infrastructure/remote/teams/message_media.rs:289)
- A reconciliação em background limita a quantidade de chats por varredura e usa intervalos explícitos para repetir e continuar o trabalho. [chat_sync_service.rs:12](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/application/chat_sync_service.rs:12) [chat_sync_service.rs:18](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/application/chat_sync_service.rs:18)
- A renderização de cada página de PDF limita o maior lado da página a aproximadamente 1800 pixels, embora o total de páginas permaneça sem teto. [message_attachment_preview_dialog.rs:2218](/Users/neverson/myspace/superior_teams/crates/superior_gpui/src/ui/chat/message_attachment_preview_dialog.rs:2218)

## Arquitetura recomendada para memória

```mermaid
flowchart LR
    A[(Turso)] --> B[Consulta paginada]
    B --> C[Janela de mensagens limitada]
    C --> D[Projeção GPUI tipada]
    D --> E[Entidades GPUI]
    F[Cache de mensagens com orçamento] --> C
    G[Perfis e imagens com eviction por bytes] --> D
    H[PDF, GIF, áudio e vídeo] --> I[Decodificação progressiva com teto]
    I --> E
    J[Reunião] --> K[Quadro mais recente com teto de pixels]
    K --> E
```

Prioridades para avaliar:

1. Liberar páginas de PDF e quadros de GIF em `finish_close()` e limitar o orçamento total de cada preview.
2. Definir retenção explícita para histórico local de busca e snapshots de conversas destacadas.
3. Evitar materializar faixas de áudio e vídeos inteiros; preferir blocos ou janelas de quadros.
4. Aplicar limites antes da alocação em respostas de perfil e antes da conversão de quadros de reunião.
5. Quantificar cópias de JSON e modelos em `sync_backend()` antes de trocar o protocolo interno.
6. Manter observabilidade separada para o LRU de mensagens e para as coleções que hoje ficam fora do seu orçamento.

## Matriz de profiling pendente

Esta auditoria é estática. Os cenários abaixo exigem execução e medição para confirmar o impacto.

| Cenário | Estado | Medidas necessárias |
|---|---|---|
| Abrir e fechar PDF de muitas páginas | Pendente | RSS/heap antes e depois, bytes e quantidade de páginas retidos |
| Abrir e fechar GIF longo | Pendente | Pico de heap, total de quadros e memória após fechar |
| Reproduzir áudio e vídeo longos | Pendente | Pico de memória, duração/quadros decodificados, uso de CPU |
| Carregar muitas páginas em várias conversas | Pendente | Tamanho de `messages`, `search_history` e RSS por página |
| Abrir/fechar várias conversas destacadas | Pendente | Número e bytes em `detached_chat_messages` após fechamento |
| Paginar um catálogo grande de chats | Pendente | Linhas e bytes nos mapas/catálogo ao longo da sessão |
| Atualizar presença e perfis continuamente | Pendente | Quantidade de entradas e bytes do cache de perfis |
| Compartilhar vídeo em várias resoluções | Pendente | Pixels por quadro, pico de buffers e taxa de quadros |
| Alternar entre páginas com snapshots grandes | Pendente | Pico de heap durante projeção e duração de `sync_backend()` |

## Limites desta conclusão

O documento registra comportamento observável no código. Ele não mede RSS, heap do processo, memória gráfica, taxa de alocação, latência, concorrência real entre decodificações ou comportamento do sistema de alocação. Os achados de crescimento identificam coleções sem política explícita no caminho revisado; não provam que um usuário típico alcançará crescimento ilimitado nem que um dos itens seja a causa de um pico observado.
