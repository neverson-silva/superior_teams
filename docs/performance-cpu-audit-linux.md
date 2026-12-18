# Auditoria forense de CPU — Linux / GPUI

**Captura:** 14/12/2026, horário local de São Paulo. **Commit:** `60642c1f7b9f8616beac40ecda399e35ac258570`. **Processo:** PID 76228, `superior-teams-desktop`, profile DEV.

## Estado e conclusão curta

Esta é uma auditoria baseada em medições reais, mas ainda não fecha a causa raiz inteira. O processo ficou sem interação humana conforme confirmado, porém não ficou sem trabalho de rede: há tráfego de entrada, reconciliação periódica e alterações no banco. Portanto, os números representam **idle humano com serviços ativos**, não um teste isolado com a rede silenciosa.

Nas janelas estáveis medidas, a CPU variou entre **28,2% e 51,1% de um núcleo lógico** em média; na janela mais recente, o p95 foi 139% e o pico 217% (uso agregado de threads, acima de um núcleo). A amostra por TID mostra 45,4% de um núcleo nos threads chamados `tokio-rt-worker`; a thread principal ficou em 7,8%, enquanto `Worker-0` a `Worker-7` do GPUI ficaram em 0,00% nessa janela.

O perfil amostrado com `perf` localiza os principais símbolos em cópia/expansão de buffers e no VDBE/BTREE do Turso. Isso confirma trabalho de CPU dentro do caminho local de banco e memória, e enfraquece a hipótese de renderização GPUI como hotspot principal nessa captura. O perfil, contudo, não liga esses samples a uma consulta ou função de negócio específica: os callchains são rasos/incompletos e os endereços do kernel não foram simbolizados.

Nenhum código de produto foi alterado; não abri nem modifiquei o banco; nenhum teste ou build foi executado. Este arquivo é o único novo artefato da auditoria.

## Ambiente medido

- Ubuntu 26.04.1, kernel 7.0.0-48-generic, x86_64, Wayland/GNOME.
- Intel Core i7-11390H, 4 núcleos físicos e 8 lógicos; 1920×1080, monitor em aproximadamente 59,96 Hz.
- Escala/DPI não foi registrada.
- Intel iGPU e NVIDIA MX450; driver NVIDIA 620.73.04. A sessão usa Wayland.
- GPUI e `gpui_platform_linux` 0.3.0; Turso 0.9.0-pre.2; Tokio 1.54.1.
- Binário em `crates/target/debug/superior-teams-desktop`. Perfil DEV, com line tables no crate principal, dependências sem debug completo e otimizações seletivas em GPUI Linux, mídia e processamento de imagem/ML.
- O workspace já estava modificado por trabalho paralelo. `app_backend.rs`, `message_engine/sync.rs` e arquivos de banco tiveram alterações em horários posteriores ao início do processo. Comparei os hunks: os trechos do loop de background, da hidratação local e de `update_conversation_preview` citados abaixo não são os trechos alterados. Ainda assim, não há fingerprint do checkout exato usado para construir o processo; o perfil `perf` aponta para o binário em execução, enquanto a leitura do código é evidência estática do checkout.

## Método e dados

No Linux, `pidstat` e `/proc` funcionaram. `perf_event_paranoid=4` inicialmente bloqueou `perf` sem privilégio; `strace` foi impedido por `ptrace_scope=1`; `bpftrace` não pôde ler os tracepoints. O usuário executou a captura privilegiada e liberou leitura do arquivo. `cargo flamegraph`, `vulkaninfo`, `intel_gpu_top`, `glxinfo` e `eglinfo` não estavam disponíveis. Não houve acesso a Instruments ou WPA/ETW.

`pidstat` informa CPU em porcentagem de um núcleo lógico. Dividir por 8 dá a fração da capacidade lógica total da máquina. Os resultados diferentes abaixo são janelas diferentes e não devem ser somados.

| Janela estável | Média usr / sys / total por núcleo | p50 | p95 | Pico | Tempo de CPU estimado | Zeros / amostras acima de 90% |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 21:14:54–21:19:53, 300 amostras | 26,41% / 1,81% / **28,22%** | 7,50% | 100% | 101% | 84,7 s / 300 s | 104 / 31 |
| 21:50:44–21:55:43, 300 amostras | 49,57% / 1,54% / **51,10%** | 41,29% | 139% | 217% | 153,3 s / 300 s | 33 / 66 |

Na segunda janela, a média equivale a 6,39% da capacidade dos oito CPUs lógicos, o p95 a 17,38% e o pico a 27,13%. A primeira equivale a 3,53% na média. O processo não ficou em 0–1% de um núcleo.

### Threads e scheduling

Na janela 21:58:22–21:59:21, `pidstat -t` amostrou o processo a **53,35% de um núcleo em média**. A soma por nome foi 45,41% em `tokio-rt-worker`, 7,78% na thread líder TID 76228 e aproximadamente 0,04% em `Timer`/`blocking-1`; GPUI `Worker-0`…`Worker-7`, `async-io`, `smol` e threads zbus/storage apareceram em 0,00% na precisão da ferramenta.

Os TIDs Tokio mais ativos foram 106554 (10,08%), 102914 (9,58%), 97677 (8,40%), 109973 (8,36%) e 109972 (7,16%). Houve aproximadamente 42,3 trocas voluntárias e 44,1 involuntárias por segundo, somadas entre as threads. Isso não é contagem de wakeups. Tokio usa o mesmo nome padrão para workers e workers de blocking pool; portanto, o nome não distingue task async de `spawn_blocking`.

A janela de TIDs foi depois da captura do perfil. O `perf report` de linha-fonte que o usuário iniciou parece ter permanecido ativo durante essa janela; isso pode ter criado contenção de scheduler no host. O CPU contabilizado por PID/TID continua atribuído ao app, mas não use esse minuto como comparação do CPU de sistema sem concorrência.

O processo tinha 45 threads e RSS de 624.156 KiB (609 MiB) perto das 22:00. Um snapshot anterior registrou 543.632 KiB; a diferença isolada não prova vazamento nem permite decompor memória por etapa.

### Decomposição observada por componente

Esta tabela não distribui artificialmente a CPU do processo. “N/M” significa que não foi isolado por profiler/contador.

| Componente | CPU média observada | CPU time observado | Wakeups/s | Evidência e necessidade |
| --- | ---: | ---: | ---: | --- |
| Processo total | 53,35% de um núcleo na amostra TID de 60 s | 32,0 s / 60 s | N/M | `pidstat -t`; processo executa múltiplas threads. |
| Tokio e blocking pool com nome Tokio | 45,41% de um núcleo | 27,2 s / 60 s | N/M | `pidstat -t`; trabalho de runtime existe, mas a ferramenta não diferencia workers de blocking. |
| Thread líder do app | TID 76228: 7,78% de um núcleo | 4,7 s / 60 s | N/M | CPU da thread toda, não é custo GPUI puro. |
| GPUI Workers 0–7 | 0,00% na precisão de `pidstat` | 0,0 s amostrado | N/M | Um minuto; layout/frame counters ausentes. Não prova ausência de frames. |
| Backend gráfico/GPU | CPU por backend N/M; NVIDIA 0% no snapshot `pmon` | N/M | N/M | i915 sem incremento no render-engine em janela anterior de 5 min; adaptador selecionado desconhecido. |
| Turso/VDBE/BTREE | N/M como CPU do componente; 9,45% dos cycle samples em símbolos Turso listados | N/M | N/M | `op_column_fetch`, `_step`, comparação de payload e BTREE. Consulta chamadora desconhecida. |
| Cópia/alocação/estruturas | N/M como CPU do componente; `Vec` fold 5,23%, `memmove` 3,86%, `memset` 1,27%, mais símbolos Tantivy/alocador | N/M | N/M | Flat profile; buffer e caller não identificados. |
| Realtime/presença/digitação | N/M | N/M | N/M | Tráfego TCP confirmado; mensagens do log fornecido são de startup, não desta janela. |
| Cache local e projeção | N/M por função | N/M | N/M | Loop de 10 s confirmado em código; query/UPDATE/watcher sem contadores ativos. |
| Imagens, animações e mídia | N/M | N/M | N/M | Nenhum pipeline de reunião foi medido. Um `request_animation_frame` existe no caminho de GIF visível em playback. |
| Logging/tracing | `log::Level::le` 1,06% e `tracing::Span::log` 0,38% dos cycle samples | N/M | N/M | Symbols medidos; não equivale ao custo total de logging. |

Os valores de threads e symbols vêm de janelas diferentes; percentuais de symbols são amostras de cycles, não CPU time de um serviço. Não os some para estimar uma distribuição exclusiva.

### Perfil de funções

O arquivo fornecido, capturado às 21:57:44, contém cerca de 2 mil samples do evento `cpu/cycles/P` e zero samples perdidos. O relatório flat, sem linha-fonte, mostrou estes maiores símbolos exclusivos do sample:

| Símbolo / área | Fração dos samples |
| --- | ---: |
| `core::slice::iter::Iter<u8>::fold` dentro de expansão de `Vec<u8>` | 5,23% |
| `libc::__memmove_evex_unaligned_erms` | 3,86% |
| `turso_core::vdbe::execute::op_column_fetch` | 3,05% |
| `Vec<tantivy_stacker::shared_arena_hashmap::KeyValue>::extend_with` | 2,46% |
| `usize::unchecked_add::precondition_check` | 2,38% |
| `turso_core::statement::Statement::_step` | 1,61% |
| comparações de payload e acesso de cursor BTREE do Turso | 3,39% combinados entre símbolos individuais |
| `libc::__memset_evex_unaligned_erms` | 1,27% |
| `log::Level::le` | 1,06% |

Outros samples incluem iteração/clonagem de estruturas Tantivy, `Jsonb::deserialize_string`, `malloc/free` e otimização de constraints do Turso. Os símbolos mais pesados vieram de threads `tokio-rt-worker` e do DSO do app. Não há símbolo de render/layout GPUI entre os símbolos individuais acima de 0,3% nessa captura.

**Limite de atribuição:** `perf report` resolveu nomes de funções, mas `addr2line` falhou ao resolver linhas (`could not read first record`); vários callchains terminam em frames desconhecidos ou endereços de kernel sem `vmlinux`. Assim, o perfil comprova instruções em funções Turso/cópia/alocação, mas não qual operação SQL, serviço de aplicação ou evento as chamou. Os 2,38% em `unchecked_add` são medidos; sem A/B de builds, não atribuo esse custo ao modo DEV.

### I/O e o significado de “idle”

Em uma janela de 400 s, `/proc/76228/io` aumentou `rchar` em 259.603.257 bytes, `wchar` em 159.919.891 bytes, `syscr` em 69.940 chamadas e `syscw` em 14.072. `read_bytes` não aumentou; `write_bytes` aumentou 381.997.056 bytes. `rchar/wchar` incluem sockets e outros descritores; `syscr/syscw` não são todos os syscalls; `write_bytes` não está atribuído a um arquivo. Não interpreto esses totais como bytes do banco.

No mesmo intervalo, o DB principal foi de 18.309.120 para 18.333.696 bytes, e o WAL de 3.007.632 para 1.388.472 bytes, com timestamps alterados. A redução do WAL é compatível com checkpoint, mas não prova por si só qual operação ocorreu; a estatística de I/O não permite atribuir a ela os 382 MB.

Em uma amostra TCP de 60 s após a confirmação de ausência de interação, os sockets associados ao processo receberam pelo menos 1,22 MB e enviaram 145,8 KB em um fluxo principal; sockets fecharam durante a janela, então isso é limite inferior. Os bytes são criptografados e não identificam mensagem, presença ou chamada HTTP. O log anexado contém seis eventos `new_message` recebidos e reconciliados, mas foi capturado durante o startup e **não** prova eventos na janela idle.

## Fluxos comprovados no código

### Loop local e reconciliação de background

`start_background_chat_sync` inicia uma task que mantém o cache e executa `sync_sweep`. Após cada sweep, lê a página local do chat selecionado e chama `maintain_message_cache`; depois dorme 1,5 s se há catálogo restante ou 10 s caso contrário. O catálogo é reaberto a cada 15 min; cada sweep consulta invalidações, uma página de catálogo e até 8 chats em rotação. A frescura local usa 120 s. Isso é trabalho periódico confirmado mesmo sem input do usuário; a intenção é reparar eventos perdidos, mas o custo por função não estava instrumentado.

Quando há um chat selecionado e mensagens, `MessageEngine::latest_messages` lê a última página e chama `update_conversation_preview`. O caminho rápido `local_latest_page` faz o mesmo. O UPDATE aceita `last_message_at >=` a hora da última mensagem e não compara os valores antigos de preview antes de gravar. O adaptador incrementa `write_generation` se Turso retorna linhas afetadas; portanto existe um caminho para gravar e emitir alteração mesmo quando a prévia é idêntica. A extensão Turso do Cargo.lock traduz UPDATE em instruções de escrita. O banco foi observado mudando, e o perfil contém VDBE/BTREE, mas **não** medi quantas dessas chamadas ocorreram nem provei que esse UPDATE causou uma fração específica de CPU.

Cada operação `run_named` executa a operação sob `spawn_blocking`, serializa o acesso por um `Mutex<Connection>` e então consulta `pragma_table_info('presence_snapshots')` para verificar `last_seen_at`. A coluna já está declarada no schema. Isso é uma consulta de schema repetida por operação e um candidato claro a trabalho desnecessário; não foi contada no processo porque `SUPERIOR_TEAMS_STARTUP_TRACE=1` estava desativado.

Uma task observa `subscribe_local_changes`, coalesce mudanças por 100 ms e recalcula unread count e a página local selecionada antes de enfileirar setters GPUI. Os setters de string comparam igualdade e evitam substituir o valor igual, mas a recomputação/serialização acontece antes. Não há contador de quantas notificações produziram invalidação visível.

### Realtime e frames

O loop de `teams_realtime` aguarda socket, comandos e timers em `tokio::select!`; ping a cada 30 s, silêncio máximo de 100 s e renovação de lease a cada 30 min são cadências de protocolo, não busy loops. Para eventos de mensagem, o código persiste a invalidação antes do ACK. Não encontrei spin loop nos caminhos lidos.

Na versão GPUI Linux Wayland 0.3.0, a janela mantém estados `Scheduled`, `AwaitingCallback`, `RescheduleRequested` e `Parked`; o código não mostra uma solicitação incondicional de frame em idle. O projeto tem 992 ocorrências estáticas de `cx.notify()`, duas de `.refresh()` e uma de `request_animation_frame()` no caminho de GIF em playback. Esses totais não são contadores de runtime. Não medi FPS, frames por segundo, layouts, invalidations nem renders por componente. A amostra de thread com GPUI Workers em 0% é evidência contra renderização contínua nesse minuto, não prova de zero frames.

O app carrega bibliotecas Vulkan Intel, Lavapipe e NVIDIA e abre um contexto DRM i915. `nvidia-smi pmon` mostrou somente o GNOME Shell; em uma janela anterior de 5 min, o contador render do i915 não avançou. O adaptador efetivamente escolhido não foi registrado: não há `vulkaninfo` nem log do adapter, portanto LLVMpipe/Lavapipe **não estão confirmados nem descartados**.

### Startup log anexado

O PID começou às 21:04:44; o arquivo de log foi capturado às 21:04:53 e mostra publicação inicial de catálogo com 103 linhas. Ele contém 682 falhas `graph_forbidden` no preenchimento de páginas esparsas e 173 batches de recuperação ChatSvc, com 196 detalhes pedidos, 196 sem card restaurado e 196 ainda não resolvidos. As respostas Graph demoraram mediana de 201 ms. A rotina tenta Graph quando uma página ChatSvc é menor que 50 mensagens e não tem próximo cursor; o código comenta que o tenant não concede `Chat.Read`. Isso é evidência de churn remoto no startup, **não** no intervalo idle de 21:50. Não é possível saber pelos logs se todos os detalhes repetem o mesmo conjunto de mensagens.

## Diagrama fiel do caminho observado

Startup: processo → runtime Tokio multithread → event loop GPUI Wayland → backend restaurado.

```mermaid
flowchart TD
  A[Loop de background Tokio] -->|10 s ou 1,5 s| B[sync_sweep]
  B --> C[Invalidações, catálogo e até 8 chats]
  C --> D[Checagem local e sync dos chats vencidos]
  B --> E[Leitura local do chat selecionado]
  B --> F[Manutenção do cache]
  D --> G[Operação DB em spawn_blocking]
  E --> G
  F --> G
  H[Evento realtime] --> I[Persistir invalidação antes do ACK]
  I --> D
  G --> J[Mutex e SQL Turso]
  J --> K[Consulta schema por operação]
  J --> L[watch de revisão quando há escrita]
  L -->|debounce 100 ms| M[Unread e página selecionada]
  M --> N[Fila GPUI]
  N --> O{Estado visual mudou?}
  O -->|Sim| P[Invalidar/redesenhar]
  O -->|Não| Q[Sem frame visual necessário]
```

O diagrama segue as chamadas encontradas no código; não é um trace instrumentado de cada transição.

## Classificação das descobertas

| Prioridade | Descoberta | Evidência | Confiança e limite |
| --- | --- | --- | --- |
| P0 | Busy loop, redraw contínuo ou software rendering inesperado | Não confirmado. GPUI Worker 0% no minuto; frame scheduler Wayland é agendado/parked; adaptador não identificado. | Alta para “não provado”; baixa para excluir outro cenário. |
| P1 | CPU recorrente concentrada em workers Tokio e funções locais de banco/memória | 45,41% de um núcleo em threads Tokio; `op_column_fetch` 3,05%, Turso `_step` 1,61%, demais VDBE/BTREE; pico total de 217% em uma amostra de 1 s. | Alta para os samples; falta caller/query e alocação por tarefa. |
| P1 | Sweep periódico executa manutenção/leitura local mesmo sem interação | Loop de 10 s, até 8 chats, chat selecionado e maintenance. | Alta para código; CPU marginal por chamada não isolada. |
| P1/P2 | Atualização de preview pode regravar o mesmo valor e acordar projeção | Leitura local chama UPDATE com igualdade de timestamp aceita; adapter publica revisão em linha afetada. | Alta para o caminho; efeito real no CPU/GPUI não contado. |
| P2 | Consulta `pragma_table_info` repetida por `run_named` | Código em todo `run_named`; coluna está no schema. | Alta para existência; custo medido pendente. |
| P2 | Cópias, crescimento de Vec/hashmap, parse e alocador | Samples em `memmove`, `Vec<u8>::extend`, `tantivy_stacker`, malloc/free. | Alta para símbolos; caller e dado que está sendo copiado não identificados. |
| P2 | `graph_forbidden`/recuperação sem payload no startup | Logs anexados: 682 falhas Graph e 196 detalhes sem restauração. | Alta para startup; sem duração completa e sem ligação ao CPU do estado ocioso. |

Não há race condition, perda de evento, starvation, lock spin ou vazamento de tasks comprovados nesta auditoria. A conexão DB tem mutex serial e espera por lock existe como hipótese de contenção; `wait_us` não foi habilitado/medido. Não houve `EXPLAIN QUERY PLAN` porque o banco vivo ficou em uso e não foi aberto nem copiado.

## Inventário de runtime e ferramentas

- Um runtime persistente do app é construído com `Builder::new_multi_thread().enable_all()` sem `worker_threads` definido. O adapter Turso compartilha o `Handle`; operações DB usam `spawn_blocking`. Há também construtores `current_thread` em helpers de catálogo/thumbnail de backgrounds de reunião, fora do cenário de reunião medido.
- Threads do processo incluem `tokio-rt-worker`, GPUI `Worker-*`, zbus/async-io e nomes internos do banco; o profile de amostra associa o on-CPU dominante a Tokio, sem indicar se é task async ou blocking.
- `SUPERIOR_TROUTER_TRACE=1` vem habilitado por padrão no script `dev`. `SUPERIOR_TEAMS_STARTUP_TRACE=1`, que conta SQL/HTTP e registra queue/wait/exec de DB, estava desligado. `set_trace_enabled` do profiler GPUI não é chamado pelo app.
- Skill aplicada: `rust-performance-optimizer`, incluindo as referências disponíveis de profiling, ambiente e profiles de compilação. Não havia outra skill Rust Optimizer listada nesta sessão.
- Sem medição: energia, frames/layouts, wakeups/s, syscalls totais, queries/s, HTTP/s em idle, tempos de lock, GPU Intel no mesmo minuto de peak CPU, uso multimídia ativo, startup CPU e comparação DEV/optimized DEV/RELEASE.
- Não medidos por falta de ambiente: macOS, Windows, X11, Wayland alternativo, reunião com áudio/vídeo/blur, scroll/troca de chats, login e sessão offline.

## Arquitetura alvo e roadmap de validação

1. **Fechar stack/callers:** preservar o `perf.data`; gerar relatório sem source lento e uma captura com callchains completos/símbolos de kernel. O perfil atual já mostra leaf symbols; o próximo passo é mapear `op_column_fetch`, cópias e optimizer a seus callers e TIDs.
2. **Instrumentar uma nova execução estável:** iniciar com `SUPERIOR_TEAMS_STARTUP_TRACE=1` para obter contadores SQL/HTTP e `queue_us`, `wait_us`, `exec_us`; adicionar contadores temporários de redraw/frames/notify, tasks, timers e mudanças visíveis, habilitados por flag e sem logging por evento. Não alterar nem zerar o banco para isso.
3. **Isolar Turso:** comparar query counts e tempo por label; verificar o custo da `pragma_table_info` repetida; comparar UPDATE de preview com igualdade versus guarda de valor; coletar plano e índices de uma cópia consistente/backup, sem disputar o DB vivo.
4. **A/B reversível:** medir em profile DEV idêntico a manutenção/sweep, a projeção e o refresh da página selecionada separadamente. Só depois decidir correções; manter uma execução real-time de controle.
5. **GPU/UI:** registrar adapter escolhido e contador do frame scheduler em idle, tela minimizada e GIF visível; coletar ferramenta de driver quando instalada. Não atribuir software rendering pela presença de uma biblioteca mapeada.
6. **Matriz e soak:** repetir 5, 15, 30 e 60 min para idle, chat aberto, segundo plano/minimizado e sync; em capturas separadas medir login/splash, chatlist, scroll, mensagem, presença, digitação, agenda e cada estágio de reunião. Rodar DEV, DEV com dependências críticas otimizadas e RELEASE com símbolos, mesmas entradas e hardware. macOS/Windows exigem máquinas próprias.

### Critérios de aceitação

- Em idle sincronizado e sem eventos remotos, 5 min estáveis: média e p95 de CPU por processo/thread publicados em unidade “núcleos equivalentes”; meta inicial do pedido, 0–1% de um núcleo, tratada como alvo condicionado ao hardware.
- Sem frame solicitado pela aplicação enquanto a janela estiver visualmente estática; frames, layout passes e invalidações medidos, não inferidos por FPS do compositor.
- Query count e HTTP count por minuto explicados por operação; nenhuma atualização de preview idêntica, schema probe ou cache maintenance recorrente sem justificativa/benefício medido.
- Nenhum `graph_forbidden` repetido para endpoint/scope sabidamente indisponível; retries/backoff idempotentes e preservação dos eventos de mensagem verificadas.
- CPU retorna ao baseline depois de reunião, GIF, scroll, desconexão e reconexão; não crescem tasks, timers, subscriptions ou filas após ciclos repetidos.
- Repetir o resultado com o mesmo build, conjunto de dados, resolução, driver e frequência de monitor; publicar mediana, p95, CPU time, switches e perfil de funções.

## O que falta para declarar causa raiz

Ainda falta associar os samples de Turso/memória a queries e callers; separar `spawn_blocking` de workers Tokio; explicar os 382 MB de `write_bytes`; medir frames e invalidations; identificar o adapter gráfico; capturar uma janela sem tráfego/reconciliação; obter query plans; rodar A/B DEV/RELEASE e o soak completo. Até isso existir, a conclusão defensável é: **o idle humano atual consome CPU relevante, os workers Tokio fazem a maior parte do trabalho observado e o profile tem hotspots mensuráveis em Turso/VDBE e cópias; a causa funcional exata permanece em investigação.**
