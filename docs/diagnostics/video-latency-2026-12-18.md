# Auditoria de latência do vídeo — 18/12/2026

## Estado

As correções de backpressure e métricas por estágio anteriores foram implementadas. A instância PID 74487 registrou a chamada de reprodução e encerrou após a falha ICE; a build seguinte contém correção da leitura PLI/FIR e da fila de access units. O log da próxima instância será `/tmp/superior-teams-profile-video-freeze-fix-2026-12-18.jsonl`. Não há medição glass-to-glass.

## Histórico e evidência anterior

`git log` contém apenas o commit inicial; as correções recentes de qualidade estão em alterações locais sem commit. Comparei o fluxo local antes e depois das alterações desta tarefa e preservei as mudanças preexistentes. O screenshot de filas fornecido pelo usuário é ilustrativo, não uma medição do aplicativo.

Na chamada registrada em `/tmp/superior-teams-profile-remote-integrity.jsonl`, antes das correções de latência desta rodada:

- A câmera local capturou e codificou aproximadamente 24 fps.
- O encode teve média entre 8,66 e 13,19 ms por janela observada; houve picos de até 112,16 ms. A métrica antiga não separava efeitos, encode e packetização.
- A fila capture→event registrou `queue_wait_ms=0` nessas janelas; isso não media o tempo até o participante remoto.
- RTP remoto informou jitter de 2,82 ms e 1 pacote perdido em 60.840. A estatística `remote-inbound rtt_ms=0` não é RTT ICE válido.
- A chamada terminou às 20:30:15Z. O PID 31762 permaneceu aberto, mas sem atividade de chamada nos eventos posteriores.

Esses dados mostram encode estável na maior parte da amostra; não provam que rede, pacing, decoder ou apresentação estavam sem atraso.

## Caminhos e fronteiras

| Estágio | Implementação e política atual |
| --- | --- |
| Captura local | Native Media Engine abre a câmera. O `camera_capture_hub` compartilha frames por consumidores; fila bounded de 2 frames agora substitui o mais antigo quando cheia. O timestamp local começa quando o worker retira o frame; não mede a fila interna do driver até a entrega. |
| Efeitos e encode | `RealtimeVideoEncoder::encode` executa o processor conectado. No macOS há rota nativa VideoToolbox/Metal ou rota externa que copia para BGRA e processa; no Linux o processor executa antes do encoder. O tempo observado pelo desktop cobre o conjunto e não separa cada efeito. |
| Packetização e transporte | Native encoder produz access units; desktop converte H.264 length-prefixed para Annex B e chama `TrackLocalStaticSample::write_sample`. A fila do canal local é limitada a 4 eventos; a fila dedicada de envio agora aceita 1 access unit pendente. |
| Jitter de entrada | `rtc-interceptor` 0.21.3 recebe vídeo com buffer temporal de 150 ms e limite de 512 pacotes por SSRC. A implementação upstream agenda cada pacote para a chegada inicial + profundidade + posição no timestamp RTP. Portanto, os 150 ms são um atraso local configurado, não uma estimativa de jitter da rede. NACK do interceptor padrão roda em intervalos de 100 ms. |
| RTP e depacketização | `webrtc`/`rtc` 0.21.3 executam ICE/DTLS/SRTP, interceptors de NACK, TWCC, RTCP RR e retransmissão negociada. Desktop lê RTP após o interceptor, depacketiza H.264 e rejeita frames incompletos após gaps. |
| Congestionamento de saída | O `register_default_interceptors` usado aqui registra NACK, TWCC receiver e RTCP reports, mas não `CongestionControl`/pacer de envio. Há limite de bitrate sinalizado pelo Teams e atualizado no encoder; não há GCC local ligado a feedback TWCC de saída. `TrackLocalStaticSample` aguarda cada pacote no canal application→driver de capacidade 256 do `webrtc` 0.21.3. Esse buffer é bounded, mas pode reter pacotes já packetizados quando o driver não acompanha; a API não expõe sua ocupação. A duração de `write_sample` e os descartes da fila de access units passam a revelar pressão do caminho, sem medir diretamente a fila interna. |
| Filas comprimidas e decoder | Uma fila comum de eventos do peer tem capacidade 64 e vídeo usa `try_send`; cada decoder remoto tem capacidade 8 access units, cobrindo a rajada máxima medida de 8, limitada por idade máxima de 150 ms desde a saída do jitter. Lacunas descartam dependentes até IDR e solicitam recuperação conforme feedback negociado. Frames comprimidos não são substituídos arbitrariamente. |
| Pixels e UI | Decoder nativo copia/converte para preview próprio; `watch` mantém o frame mais recente por participante. Conversão para `RenderImage` roda em `spawn_blocking`; fila de UI é aguardada. GPUI possui upload/composição e sincronização final. O timestamp de aplicação na UI não é timestamp de apresentação física na tela. |

## Correções nesta rodada

1. **Fila raw de câmera:** o consumidor não descartava o frame antigo ao encher a fila; isso podia manter trabalho obsoleto se encode/efeitos atrasassem. A fila bounded agora substitui o frame mais velho e mantém a captura próxima do tempo real.
2. **Fila de saída H.264:** a política anterior substituía access units comprimidas mais novas sem conhecer dependências entre frames. Agora existe uma fila limitada de um access unit; ao saturar, deltas são descartados até o próximo IDR, que é solicitado ao encoder. Pedidos locais repetidos têm intervalo mínimo de 1 s. Isso preserva a cadeia de referências e impede acumular histórico comprimido.
3. **Tempos locais:** o profiling grava p50/p95/p99/máximo para captura até início do encode, encode, packetização, espera pelo evento, captura até `write_sample`, duração de `write_sample`, recepção após jitter até decoder, decode, conversão de pixels, publicação até conversão de UI e fila/aplicação na UI.
4. **Jitter de entrada:** profiling agora mede o tempo real entre entrada e liberação pelo interceptor por SSRC, profundidade pendente e high-water mark. Isso mede explicitamente a parcela fixa de jitter-buffer e a variação de scheduling.
5. **RTC stats:** o log do candidate pair selecionado inclui RTT ICE quando a implementação fornece `current_round_trip_time`; não substitui uma medição de ida e volta entre duas telas.

## Leitura do risco e próximo ajuste

O buffer de 150 ms é uma fonte conhecida e quantificada de latência recebida. Ele foi mantido nesta build porque o NACK padrão repete a cada 100 ms e o RTT real da chamada anterior não foi registrado; reduzir a profundidade sem o RTT pode tornar retransmissões inúteis e reintroduzir gaps de H.264. A janela de 150 ms não garante recuperar uma retransmissão quando `100 ms + RTT + resposta do servidor` excede a profundidade.

No envio, a ausência de GCC/pacer do lado local é uma lacuna arquitetural confirmada, mas ainda não é causa confirmada do atraso percebido: o Teams envia limites de bitrate e o transporte pode operar bem abaixo da capacidade do caminho. Adicionar um pacer sem medir pode introduzir fila adicional; primeiro correlacionar RTT, bitrate disponível, tempo de `write_sample` e percepção do segundo cliente.

O log atual não permite atribuir a latência percebida a uma etapa única. O próximo teste deve observar, na mesma chamada: residência no jitter, idade após jitter, tamanho/descartes das filas de decoder e envio, RTT ICE, percentis de `write_sample`, FPS codificado/decodificado e tempo da UI. Se a residência ficar perto de 150 ms em condições de rede estáveis, reduzir essa parcela exige escolher a profundidade junto com RTT e intervalo de NACK, validando perdas; não aumentar buffer nem forçar resolução/bitrate.

O A/B hardware/software de decoder segue disponível em build DEV via `SUPERIOR_REMOTE_VIDEO_DECODER=software`; confirmar backend efetivo nos logs antes de comparar. Effects A/B precisa de uma chamada por configuração, pois as rotas externas podem executar inferência síncrona dentro do encode.

## Reprodução do congelamento e novas correções

Na chamada registrada pelo PID 74487, o SDP remoto negociava `nack pli` e `ccm fir` para H.264, mas `TrackRemote.codec()` retornava `rtcp_feedback=[]`. A aplicação, portanto, não emitia recuperação PLI/FIR após overflow ou perda de referência. O RTP de vídeo continuou em torno de 30 access units/s; o decoder teve janelas com 0 FPS e `waiting_for_idr=true`. A fila limitada a 5 perdeu access units em rajadas; foram observados até 8 access units chegando praticamente juntos, e até 3 descartes por janela. O frame expirava após 2 s, por isso o tile parecia desligado.

O decoder em si não explica esse intervalo: nas janelas medidas, decode p50 ficou aproximadamente entre 0,9 e 1,4 ms e conversão p50 abaixo de 0,25 ms. A espera aconteceu antes da apresentação porque faltava recuperação de referência; a publicação parava quando o worker aguardava IDR.

O mesmo track teve silêncio RTP de 5,6 s enquanto ICE mudou para `Disconnected`; a conexão passou a `Failed` 26 s depois e o track fechou com idade de 33,7 s desde o último pacote. RTT ICE variou de 268 a 421 ms. Essa queda explica o fechamento final, mas é distinta dos congelamentos anteriores causados pelo decoder aguardando IDR.

O log do jitter buffer registrou residência p50 de 325–712 ms com profundidade configurada de 150 ms. O valor é anormal em relação à profundidade configurada; a instrumentação mede da chegada do pacote ao interceptor até a liberação, mas ainda precisa ser validada contra outro ponto de timestamp para atribuir exatamente a parcela adicional. A janela não foi reduzida sem considerar que o RTT medido excedeu 150 ms e tornaria NACK/RTX tardios.

A build seguinte altera duas políticas: lê PLI/FIR do SDP remoto por MID/payload quando a API de track omite feedback e eleva a capacidade da fila comprimida a 8, com o mesmo limite de idade de 150 ms. A capacidade maior absorve a rajada realmente observada; o deadline impede reproduzir um backlog de frames antigos. A nova chamada ainda precisa confirmar zero descartes nessas rajadas, envio de PLI/FIR e recuperação do IDR.

## Instrumentação DEV-only e privacidade

Os eventos de percentis e jitter são compilados somente com `dev-profiling` e dependem de `SUPERIOR_MEETING_TRACE=1`. Não capturam imagem nem áudio. Snapshots de pixels permanecem opt-in por `SUPERIOR_REMOTE_VIDEO_SNAPSHOT_DIR`; sem essa variável, nenhum conteúdo da chamada é gravado.

Tempos locais usam relógios monotônicos do próprio processo. Não comparar `Instant` entre máquinas. O desktop não recebe o instante de captura físico da câmera nem callback GPUI de apresentação na tela; logo, os números atuais não são glass-to-glass. Para isso, usar fonte sintética com timecode visível ou gravação de referência em dois clientes sob relógios sincronizados e declarar a margem de erro.

## Validação e limites

- `rustfmt --edition 2024 --check` nos arquivos Rust desta alteração: passou antes das últimas alterações.
- `cargo fmt --manifest-path crates/native-media-engine/Cargo.toml --check`: passou.
- `cargo fmt --manifest-path crates/desktop/Cargo.toml --check`: bloqueado por formatação preexistente em `src/ui/app/root/backend_sync.rs`, fora do escopo desta correção; o arquivo foi preservado.
- `cargo check --manifest-path crates/desktop/Cargo.toml --target-dir crates/target --features dev-profiling`: passou após as mudanças desta rodada, com warnings existentes no workspace.
- `cargo check --manifest-path crates/desktop/Cargo.toml --target-dir crates/target`: passou.
- `cargo test --manifest-path crates/desktop/Cargo.toml --target-dir crates/target --test remote_video_integrity`: 11 passaram.
- O teste unitário filtrado para feedback SDP falhou antes de executar porque outros testes GPUI no binário não compilam: faltam `TestAppContext`, `VisualTestContext` e `run_test` em `src/ui/chat/chat_list_item.rs`.
- `cargo test --manifest-path crates/native-media-engine/Cargo.toml -p superiorteams-media-core --test video_queue`: 1 passou.
- `cargo build --manifest-path crates/desktop/Cargo.toml --target-dir crates/target --features dev-profiling`: passou para a correção antes do empacotamento; o empacotador ainda precisa confirmar abertura da instância corrigida.
- Log DEV da chamada de reprodução: `/tmp/superior-teams-profile-video-freeze-2026-12-18.jsonl`.
- Sem chamadas reais pós-correção, rede simulada, comparação com cliente original, teste de soak ou A/B de efeitos/decoder nesta etapa.
- A compilação nesta máquina macOS não valida Windows/Linux. O caminho desktop para decoder realtime no Windows permanece indisponível; Linux/macOS têm adapters próprios e requerem execução nativa para validar driver, encoder, superfícies e sincronização.
- Não inferir GPU utilization, upload de textura ou apresentação física a partir da medição de aplicação UI.

## Referências de implementação

- `crates/desktop/src/application/meeting_call.rs`
- `crates/desktop/src/infrastructure/local/camera_capture_hub.rs`
- `crates/desktop/src/infrastructure/remote/meeting_rtc.rs`
- `crates/desktop/src/infrastructure/remote/meeting_rtc/video_jitter.rs`
- `crates/native-media-engine/crates/media-core/src/video_queue.rs`
- `crates/native-media-engine/crates/media-application/src/ports/video_io.rs`
- `crates/native-media-engine/crates/media-platform/src/adapters/macos.rs`
- `crates/native-media-engine/crates/media-platform/src/adapters/linux_video.rs`

## Atualização: vídeo remoto congela e desaparece

Na instância PID 37547, uma janela do decoder registrou 1,3 FPS e 2.505 descartes dependentes às 22:10:51Z; às 22:10:56Z voltou para 30,3 FPS e decode p50 de 1,246 ms. Mesmo assim, o ingresso continuou entregando ~30 access units/s até 22:11:17Z, com até 26 descartes em uma janela de 5 s. A build antiga só escrevia uma janela do decoder depois de frames decodificados; a ausência de novas janelas depois de 22:10:56Z não mostra se ele estava aguardando IDR ou deixou de consumir a fila. Isso coloca o congelamento depois da recepção RTP, mas ainda não identifica a subetapa exata.

O contador RTP de vídeo aumentou até **36.032 pacotes / 39.823.351 bytes às 22:11:20Z** e permaneceu idêntico até **22:35:26Z**. ICE/DTLS continuaram conectados. O log antigo não registra o motivo de fechamento do track, portanto esse silêncio não distingue câmera remota desativada, parada na origem/servidor ou perda do caminho de mídia. A UI remove o último frame depois de 2 s sem frame decodificado, fazendo o vídeo parecer desligado localmente; isso não prova que a câmera ou o track remoto fecharam.

As alterações atuais acrescentam:

- Detecção de 750 ms sem pacote RTP de vídeo; marca recuperação e solicita PLI/FIR somente conforme feedback negociado, com intervalo de repetição progressivo de 1 a 4 s.
- Ao voltar RTP após o silêncio, reinicia o depacketizer, incrementa a geração de descontinuidade e mantém o decoder aguardando IDR.
- Eventos DEV-only `meeting_remote_video_stall`, `meeting_remote_video_resumed` e `meeting_remote_video_track_closed`, com contadores e idades do último pacote/access unit. `meeting_remote_video_frame_expired` registra quando o frame some da apresentação após o timeout existente de 2 s.

Para permitir a validação, corrigi os bloqueios mínimos de compilação já presentes no fluxo de emoji/GIF e na closure de persistência, mantendo o comportamento existente. Depois disso, checks default e `dev-profiling` passaram; `cargo build --features dev-profiling` terminou em 38,15 s e o empacotador abriu PID 74487. O teste `remote_video_integrity` passou com 11/11 casos e o teste nativo `video_queue` passou com 1/1 caso. Esses testes cobrem integridade de H.264 e política da fila raw; não simulam silêncio RTP, PLI/FIR, perda real, nem recuperação do servidor.

O `cargo fmt --check` completo continua apontando formatação preexistente em arquivos alterados de rich media (`ui/app/root.rs`, `ui/chat/mod.rs`, `rocks_database.rs` e `teams/messages.rs`). `rustfmt --check` direcionado aos arquivos de mídia `meeting_call.rs` e `meeting_rtc.rs`, além de `git diff --check`, passou. O watchdog novo ainda não foi validado em tráfego real.

### Reprodução atual e limite de idade no jitter — PID 99936

Na chamada observada em `/tmp/superior-teams-profile-video-freeze-recovery-check-2026-12-18.jsonl`, o usuário confirmou congelamentos e desaparecimento intermitente do vídeo remoto. O SDP negocia PLI/FIR, mas este log não contém eventos que provem o envio RTCP ou o recebimento desses pedidos pelo mixer.

Há evidência nova de atraso antes do decoder. Às 23:58:40Z, o interceptor registrou residência p50 de **1.960 ms** e p95 de **1.996 ms** com profundidade configurada de 150 ms. Às 23:58:46Z, recebeu 1.585 pacotes e liberou 61 na janela; a contagem instrumentada de pacotes ainda não liberados chegou a 635. Esse contador é uma aproximação da aplicação, não uma consulta à ocupação interna exata. Na janela seguinte, a fila do decoder descartou 18 access units e observou rajada de 18; o decoder caiu a 14 fps, acumulou descartes dependentes e aguardou IDR. Às 23:59:14Z, o último frame expirou após 2,1 s. Esses eventos reproduzem o caminho que faz o tile desaparecer.

O candidate pair permaneceu `Connected`, com RTT variável e picos acima de 500 ms. Entre 23:54:02Z e 23:55:14Z, os pacotes RTP de entrada avançaram de 224.198 para 227.977 e o contador cumulativo de perda permaneceu em 1.810. Isso descarta uma queda ICE nesse subintervalo; o contador é cumulativo e não descarta congestão ou pausas de uma camada/SSRC.

A causa local comprovada é a ausência de idade máxima de parede no caminho de jitter: um gap à frente impede a liberação ordenada, enquanto pacotes posteriores se acumulam até a capacidade de 512 e parte do GOP comprimido é descartada. A contagem `pending` da instrumentação é um contador do wrapper, não a ocupação interna exata. A idade foi medida entre entrada e liberação no interceptor; a biblioteca não expõe sua ocupação interna.

Correção preparada em `meeting_rtc/video_jitter.rs`: por SSRC, agendar deadline adicional de 300 ms, reancorar o estado do jitter quando vence, descartar saídas antigas ainda enfileiradas e deixar a descontinuidade acionar a recuperação por IDR/PLI já existente. Os 300 ms preservam os 150 ms configurados mais uma janela de tolerância. A mudança não aumenta buffers nem altera resolução/bitrate. Foram adicionados testes unitários para o deadline, a movimentação do primeiro pacote pendente, wrap da sequência e reinício de timestamp. A nova lógica ainda não está no PID 99936 e aguarda check/teste de build e nova chamada fora da execução atual.

Durante a chamada atual, às 00:25:31–00:26:16Z, o jitter registrou residência p50 de **1,59–1,70 s**, p95 de até **1,70 s** e até 519 pacotes pendentes no contador do wrapper. Em janelas coincidentes, o decoder variou entre 15,2 e 30 FPS e descartou até 74 access units por dependência H.264. O frame expirou repetidamente com idade de 2,06–2,46 s, quando o usuário relatou que o vídeo some. As operações de decode e conversão permanecem rápidas quando há frames válidos.

Às 00:24:35Z, o monitor do track registrou 1,168 s sem pacote; o evento de retomada às 00:24:41Z anotou **7,371 s** desde o pacote anterior e somente um pacote adicional no contador daquele track. ICE/DTLS permaneceram `Connected`, com RTT variável de 277 a 556 ms. Ao mesmo tempo, o contador agregado de RTP de vídeo do MID 2 continuou crescendo. Portanto, há uma pausa comprovada no callback do SSRC/track monitorado, mas os dados atuais não distinguem pausa da camada remota, redistribuição de SSRC/RTX ou problema de entrega/demultiplexação no receiver. Não atribuir essa pausa ao servidor sem alinhar os contadores por SSRC.

As janelas mostram p95 de espera local no decoder entre cerca de 2 e 14 ms durante a degradação; não explicam sozinhas o atraso de segundos. A fila compartilhada de eventos RTC ainda não tinha sua espera medida diretamente. A alteração em preparação registra idade e profundidade observada dessa fila e remove a seleção tendenciosa do loop; isso é uma hipótese secundária a validar depois do limite de idade do jitter.

Risco a validar: o rebase descarta a cadeia comprimida pendente do SSRC e precisa de um IDR para recuperar imagem limpa; a cadência do PLI e a resposta do mixer Teams precisam ser medidas após a build. A chamada atual não valida a correção, pois o processo ativo contém o binário anterior.

### Nova amostra antes do rebuild — PID 70901

A chamada desta instância conectou às **01:13:59Z** e terminou às **01:16:15Z**. O log é `/tmp/superior-teams-profile-video-latency-recovery-2026-12-18.jsonl`, run ID `e993f4c1-21c9-4dca-8873-dddbd40edf1a`.

O RTP de vídeo de entrada continuou avançando; as amostras RTC reportaram `packets_lost=0` e jitter de aproximadamente **0,3–1,7 ms**. O RTT do candidate pair variou de **334 a 549 ms**. Isso não descarta perdas internas ao interceptor nem pausas de um SSRC. A câmera local estava desligada, então esta amostra não mede o atraso de envio.

O limite de residência configurado era 300 ms. A sessão registrou **45 rebases do jitter** e **17 pedidos PLI**. Em janelas de 5 s, houve períodos com 5 rebases, 453–463 pacotes pendentes descartados e 101–147 pacotes antigos descartados na saída. Nos mesmos períodos, o ingresso caiu a 17–19 access units/s; o decoder caiu a 5,3–11,3 FPS, descartou 40–62 dependentes e chegou a `waiting_for_idr=true`. Em outras janelas, recebeu 30 FPS e decodificou 23,5–29,9 FPS sem descartes por dependência.

Quando frames foram processados, o custo do decoder permaneceu baixo: p50 de aproximadamente 1,2–2,1 ms. A espera p95 das filas do decoder chegou a 9–11 ms e o p95 da aplicação na fila de UI ficou entre 11 e 15 ms, com máximo de 76 ms em outra janela. Esses tempos podem afetar o pacing, mas não explicam sozinhos os frames expirados após 2,0–2,5 s.

Foi observado um silêncio de 804 ms no callback do track, seguido de retomada após 815 ms. Perto da saída da chamada, houve novo silêncio de 1.233 ms e o track terminou enquanto a reunião já estava em `leaving`; esse último fechamento não prova uma queda espontânea da câmera. Os contadores RTP agregados seguiram aumentando durante a chamada.

**Conclusão provisória:** a correlação entre rebases que descartam pacotes, dependências H.264 descartadas e espera por IDR torna a recuperação no caminho do jitter uma hipótese prioritária para os congelamentos desta amostra. Ainda não prova causalidade: a pausa do callback pode começar antes do jitter, e o relatório RTC não expõe perdas por sequência para esse SSRC. A renderização não aparece como origem dominante; quando há frames, processamento e filas ficam na escala de milissegundos. Validar a nova build com outra chamada e comparar a contagem de rebases, dependências, PLIs e pausas do track antes de alterar novamente a política.

A build refatorada passou no `cargo build --features dev-profiling` e abriu pelo `run-macos-app.sh` no PID **82794**. A execução atual usa o log `/tmp/superior-teams-profile-video-latency-refactor-retry-2026-12-18.jsonl` (run ID `8d901485-15b4-41f8-97ac-35fbb6fc0e76`).

### Correção da leitura do jitter e chamada do PID 82794

O PID 82794 contém a implementação anterior, não a alteração em desenvolvimento. A descrição acima de “ausência de idade máxima” estava imprecisa: havia limite de 300 ms no wrapper, mas ao vencê-lo ele limpava e religava o jitter buffer inteiro. Isso descarta pacotes de vídeo de vários timestamps e explica a correlação com dependências H.264 descartadas; não demonstra que todo congelamento comece nesse ponto.

Na chamada observada em 19/12, o buffer reportou profundidade nominal de 150 ms e residência p50 de 150 ms nos trechos estáveis. Em janelas ruins, a residência p50 subiu para **208–278 ms**, com p95 até **278 ms** e `rtp_timestamp_lead` p95 até **246 ms**. Uma janela registrou 3 rebases e 356 pacotes pendentes descartados. As estatísticas RTC mantiveram perda RTP em zero e jitter medido na escala de poucos milissegundos, embora o RTT do candidate pair estivesse em centenas de milissegundos. A biblioteca não informa perda por sequência para o SSRC monitorado, portanto zero no relatório RTC não exclui descarte no interceptor ou perdas antes desse ponto.

Na mesma chamada, a entrada variou entre **18 e 30 access units/s** e aproximadamente **0,99–2,39 Mbps** em 1280×720. Em uma janela de 5 s, 50 das 130 unidades recebidas não produziram frame decodificado e houve períodos com `waiting_for_idr=true`; em outras janelas, entrada e decode voltaram a ~30 FPS sem descartes dependentes. O decoder manteve p95 perto de **2,0–2,2 ms**, a conversão abaixo de **0,4 ms** e a espera de UI tipicamente abaixo de alguns milissegundos. Um frame remoto expirou depois de 2,13 s e o cliente enviou PLI. Esses valores apontam para interrupções de continuidade antes ou durante a decodificação, não para custo dominante de conversão ou composição.

No fim desta chamada, o RTT ICE oscilou de aproximadamente **326 ms a 851 ms** e o jitter RTP chegou a **13,6 ms** em uma amostra, enquanto outras ficaram abaixo de 1 ms. O relatório continua mostrando `available_in_bps=0`, então esse campo não fornece uma estimativa utilizável para explicar as mudanças entre ~1 e 2,4 Mbps. As variações de bitrate e FPS podem incluir adaptação feita pelo participante remoto/mixer; a evidência local mostra que os rebases do interceptor coincidem com parte das quedas, mas ainda não separa toda a variação da origem e da rede.

A correção em `meeting_rtc/video_jitter.rs` troca prazos ancorados no RTP por chegada monotônica local, com 80 ms para reordenação e 300 ms de idade máxima. A fila por SSRC continua limitada a 512 pacotes. Na expiração, o código descarta somente os pacotes retidos do timestamp vencido, registra um tombstone limitado para ignorar fragmentos tardios e preserva o estado de sequência; não faz `unbind`/`bind` do stream. O heap de chegadas também evita varrer todos os pacotes a cada leitura; ele descarta registros expirados de forma preguiçosa conforme os pacotes saem.

Validação em 19/12: `cargo fmt --manifest-path crates/desktop/Cargo.toml --check` passou; `cargo check --locked --features dev-profiling --bin superior-teams-desktop` passou; os cinco testes `video_jitter::tests` passaram; `remote_video_integrity` passou com **11/11**. A build `dev-profiling` foi empacotada e aberta no PID **14199**, `run_id=5bd0f348-59a1-499c-a2c2-c6da83f8a628`, com log `/tmp/superior-teams-profile-video-jitter-local-deadline-2026-12-19.jsonl`. Ainda falta tráfego de reunião nesta build para comparar residência, rebases, pacotes descartados, FPS e recuperação do decoder contra o PID 82794. O caminho de trace de GPU foi configurado, mas o arquivo ainda não apareceu no início da sessão.

### Auditoria adicional de envio — 19/12

O usuário confirmou que envio também apresenta qualidade ruim, congelamentos e
fantasmas. A amostra `video-followup-2026-12-19`, run
`d7fd3225-4fac-4a24-8fbc-dfb71a265d0e`, contém captura de câmera a **21,4 FPS**.
Às 02:23:42Z, captura observada → escrita no track registrou p50 **6,27 ms**,
p95 **10,81 ms**, máximo **14,17 ms**, e escrita p95 **0,257 ms**. Essa medição
anterior atribuía cada saída ao input da iteração atual, portanto subestima
qualquer espera interna assíncrona do encoder. Não mede chegada ao servidor,
apresentação no outro cliente nem glass-to-glass.

O código da dependência resolvida `webrtc 0.21.3`,
`media_stream/track_local/static_sample.rs`, avança o relógio RTP por
`Sample.duration * clock_rate`; `Sample.timestamp` não define o timestamp RTP.
O worker informava sempre a duração nominal do encoder (1/30 s), inclusive
quando captura/efeitos/descartes diminuíam o FPS. A 21,4 FPS, isso representa
aproximadamente **0,713 s de tempo RTP por segundo real** (cálculo, não medição
remota). Pausas para IDR também desapareciam desse relógio. É uma inconsistência
comprovada no produtor; sua contribuição exata aos sintomas depende de teste
com outro cliente.

Correções desta rodada:

- Relógio RTP de vídeo derivado de um epoch monotônico local e do instante
  observado do frame que gerou cada saída. O adapter avança a biblioteca com
  uma amostra H.264 vazia (não produz pacotes, não gasta sequence numbers) e
  escreve a imagem com duração zero. A biblioteca mantém packetização, SRTP,
  transporte e geração de sequence numbers. Áudio mantém seu contrato atual.
- Correlação limitada a 64 submissões por sequência; saídas assíncronas não são
  mais atribuídas ao frame da iteração atual. Gaps de captura raw são seguros;
  gaps entre inputs submetidos e outputs recebidos levam a recuperação por IDR.
  Saídas sem correlação são descartadas sem inventar instante de captura.
- Depois de saída perdida, nenhum P-frame dependente continua a cadeia até IDR
  real (NAL tipo 5). Solicitações de recuperação repetem no máximo uma vez por
  segundo. A fila de escrita da câmera também repete pedidos durante a espera.
  Um frame descartado internamente antes de codificar pode gerar recuperação
  conservadora; a cadência disso precisa ser medida no backend real.
- Evento DEV-only `meeting_video_encoder_gap`, sem conteúdo de reunião, permite
  correlacionar perdas do encoder com a recuperação e os percentis existentes.

Recepção na amostra anterior: a fonte remota desapareceu do roster às 02:22:28Z
e o pedido mudou para gallery; voltou às 02:23:45Z e o pedido focused foi aceito
às 02:23:47Z. O callback retomou após 79,6 s; chegou a 1280×720 e ~30 FPS,
~2,05 Mbps. Isso não identifica o motivo da ausência (ação do participante,
signaling, origem ou entrega). O usuário não confirmou uma pausa percebida às
02:21:28Z. Não usar esses eventos como prova de falha do decoder ou de câmera
remota manualmente desligada.

As duas instâncias anteriores também abortaram em código GPUI de configuração
de aparência; isso requer diagnóstico separado. Esta rodada não corrige esse
panic. Nenhum processo estava ativo no início da implementação. Faltam comparação
real antes/depois do envio, testes de rede, A/B de hardware/software, efeitos e
validação nativa Windows/Linux. Nenhuma imagem ou vídeo foi gravado nesta rodada.

Validação desta rodada: `outgoing_video_timing` **3/3**, incluindo o packetizer
H.264 real da dependência (amostra vazia não gera pacote nem lacuna de sequência,
tempo RTP acompanha FPS variável/pausa/wrap); `remote_video_integrity` **11/11**;
`cargo check --features dev-profiling --bin superior-teams-desktop` passou;
`cargo fmt --manifest-path crates/desktop/Cargo.toml --check` passou;
`git diff --check` passou e `git status --short -- vendor` permaneceu vazio.
O retry do IDR da fila de escrita foi incluído depois do check e está sendo
compilado pelo empacotador; os testes de relógio/correlação não exercitam uma
sessão VideoToolbox física. Um bloqueio de compilação concorrente em
`fluent-ui/src/foundations.rs` exigiu apenas tipar a lista de fallbacks como
slice, preservando as famílias de fontes existentes.

Build final `dev-profiling` passou em 38,82 s, incluindo retry da fila de escrita;
empacotada e iniciada no PID **35031**, run ID
`0996477e-fc53-43d4-be51-bc4e2dbbbaa5`, log
`/tmp/superior-teams-profile-bidirectional-video-clock-2026-12-19.jsonl`.
Processo ativo e amostras de recursos confirmados. A abertura da janela e o
tráfego de reunião ainda dependem da confirmação/entrada do operador.

### Chamada de recepção — PID 40736, 19/12 13:15–13:20 UTC

Run `8d52170c-a2e7-4d7d-b99d-ef297ffd746c`, log
`/tmp/superior-teams-profile-bidirectional-video-restart-2026-12-19.jsonl`.
O usuário optou por analisar **somente recepção**. A câmera local permaneceu
desligada e nenhum teste de envio foi validado nesta chamada. Inspeção pontual
da janela confirmou ícone de câmera riscado/avatar local. Cliques de automação
não produziram evento `meeting_media_control`; não atribuir isso a falha do
backend de mídia. Não houve gravação de frames de diagnóstico no filesystem.

Pedido focused aceito às 13:15:39Z. Primeiro frame 284×160, 1280×720 às
13:16:01Z (~22 s). A janela inicial recebeu ~10 FPS/45 kbps; depois chegou a
~30 FPS/2,5 Mbps. Entre 13:16:19Z e 13:16:30Z, decode p95 1,31–1,38 ms,
espera p95 no decoder 18–19 µs, residência no jitter p50 ~98 ms/p95 ~104 ms,
sem novos descartes de unidades comprimidas ou dependências nesse intervalo.
Isso não mede latência de câmera remota até apresentação física.

Duas pausas detectadas no callback RTP:

- 13:17:34Z: contador de 24.560 pacotes. Continuou idêntico na amostra RTC de
  13:17:39Z; ICE conectado e RTT ~314 ms. Frame expirou às 13:17:35Z com
  2.279 ms; PLI às 13:17:34, :37 e :41. Retomada às 13:17:42Z, após 9.002 ms.
  Janela seguinte entregou 47,9 FPS em rajada; decoder acompanhou sem descartes
  dependentes, fila máxima 7 e espera de decode p95 ~4,95 ms.
- 13:18:15Z: nova detecção; retomada às 13:18:16Z após 1.994 ms. Houve descarte
  de cinco unidades vencidas no jitter por 300–301 ms durante essa recuperação.
  A origem desses pacotes retidos ainda precisa ser identificada.

O roster manteve a fonte remota presente desde 13:15:37Z; não houve troca do
pedido focused para gallery nessas pausas. Depois da recuperação, voltou a
~30 FPS sem descartes no decoder; bitrate variou até ~989 kbps às 13:20:02Z.
Bitrate menor isoladamente não demonstra congestão ou qualidade pior (pode ser
VBR/conteúdo). Os contadores RTC são atualizados no endpoint **depois** dos
interceptors; sua parada não prova ausência de UDP na rede. As janelas de
jitter são emitidas ao liberar pacote, portanto não oferecem heartbeat durante
silêncio. Não atribuir a pausa à origem, à rede ou ao servidor com esses dados.

Próxima instrumentação preparada (DEV-only + SUPERIOR_MEETING_TRACE):
`meeting_video_ingress_gap`, observado antes de reordenação/rejeição no jitter,
registra gaps no relógio de chegada do transporte e na invocação local,
atraso entre ambos, diferenças de sequência e de timestamp RTP. Isso permite
comparar pausa da linha temporal, lacunas de sequência e atraso do driver.
A contagem modular pode ser ambígua em intervalos muito longos; o evento não é
uma estimativa de packet loss nem de glass-to-glass. Não modifica filas,
deadlines, codec, resolução ou política de recuperação da chamada ativa.

A nova instrumentação passou no check com `dev-profiling`, no fmt do desktop e
em `git diff --check`; `vendor/` sem alterações. Build terminou em **50,79 s**
com warnings existentes. Houve bloqueio concorrente nos imports de
`fluent-ui/src/gallery_motion.rs` após reorganização dos exports; ajuste mínimo
apontou os tipos para `components` e `foundations`. Nenhum teste automatizado
novo nesta rodada (mudança somente de diagnóstico); a chamada no PID 40736 não
contém o evento novo. O log rotacionou: evidências iniciais também estão em
`superior-teams-profile-bidirectional-video-restart-2026-12-19.jsonl.1`.
Até 13:21:13Z, mantinham-se duas pausas detectadas; última janela ~30 FPS,
2.491 kbps, sem descartes de decoder. A próxima execução é necessária para
validar o observador antes do jitter e discriminar as hipóteses restantes.

### Retomada com sequência íntegra — PID 48149

Run `feaead72-ccd4-4ce1-870a-4176ed6d0a15`, log
`/tmp/superior-teams-profile-receive-ingress-2026-12-19.jsonl`.
Às **13:24:45.233Z**, `meeting_video_ingress_gap` mediu:

| Campo | Valor |
|---|---:|
| Intervalo de chegada antes do jitter | 1.000 ms |
| Intervalo entre observações locais | 1.001 ms |
| Chegada → observação | 149 µs |
| Sequência anterior / atual | 12233 / 12234 |
| Avanço de timestamp RTP | 93.655 ticks = ~1.040 ms |

Não houve lacuna na sequência desse SSRC nessa transição. O avanço do relógio
RTP acompanhou a pausa. Isso é compatível com interrupção anterior ao jitter
sem perda de referências no fluxo entregue, e não demonstra retenção no
jitter ou processamento local de ~1 s. Não separa câmera original, mixer,
rede e eventuais renumerações anteriores ao cliente; o instante de chegada
foi fornecido pelo transporte, não por timestamp físico no kernel.

Às **13:24:45.361Z**, a mesma retomada levou o código ativo a reiniciar o
`H264Depacketizer` e incrementar `discontinuities` somente porque o intervalo
era maior que 750 ms. A geração é consumida pelo worker do decoder como perda
de referências e exige IDR. O parser já valida sequência, quadros parciais e
fragmentos, e a troca de SSRC já possui reset próprio. O reset por tempo é
portanto uma invalidação local sem evidência de dano. Nesta amostra o IDR veio
rapidamente e não houve descartes dependentes na janela; não atribuir a ele
sozinho a qualidade ruim ou todas as pausas anteriores.

Correção: remover somente o reset/incremento de geração por silêncio. Manter
detecção de stalls, feedback PLI/FIR negociado e limitado, reset por SSRC,
descarte de unidades vencidas e validação de integridade no depacketizer.
O evento de retomada passa a `action=validate_rtp_continuity`.
Dois casos de regressão exercitam pausa longa com sequência contínua (inclusive
wrap) e pausa acompanhada de sequência perdida, que continua invalidando
referências. O comportamento de rede não foi alterado.

A recepção chegou a 1280×720 às 13:24:52Z (~9,5 s após primeiro frame desta
execução). Até 13:26:13Z, havia somente o gap inicial, sem novos stalls; última
janela 29,9–30 FPS/~2,49 Mbps e decoder p95 ~1,84 ms, sem descartes dependentes.
Houve um descarte de unidade vencida no jitter às 13:25:08Z (301 ms, 10 pacotes),
ainda a correlacionar com carga e recuperação. O vídeo desta chamada continua
no binário anterior à remoção do reset: não é validação pós-correção.

Validação automatizada: `remote_video_integrity` **13/13**,
`outgoing_video_timing` **3/3**; fmt do desktop passou. Os testes exercitam o
parser e a temporização, não simulam toda a sessão RTC/decoder físico. O primeiro
check/teste encontrou imports ausentes em `fluent-ui/src/icons.rs`, arquivo de
refatoração concorrente: ajuste mínimo importou `Styled` e `IntoElement`.
As compilações/testes ocorreram com a chamada ativa: suas janelas de carga não
são comparações controladas de performance. O gap inicial às 13:24:45Z precede
essas compilações. Até 13:27:23Z não surgiu outro gap >=750 ms na entrada.

Build final com `dev-profiling` passou em **1m25s**; check com a mesma feature
passou em **44,34 s**. `git diff --check` passou e nenhum arquivo em `vendor/`
foi alterado. Às 13:28:49Z, última janela da instância antiga estava em ~30 FPS,
2.497 kbps, sem descarte de fila; ainda havia somente um gap de ingresso
registrado. Binário corrigido pronto em `crates/target/debug`, aguardando fim
da chamada ativa para empacotar/reiniciar e validar a mudança real.

### Primeira observação com a continuidade corrigida — PID 55004

Log `/tmp/superior-teams-profile-receive-continuity-2026-12-19.jsonl`, run
`b8255af1-1673-447f-9bde-a02f6766bcdd`. Chamada conectada às 13:31:55Z;
pedido focused aceito às 13:32:17Z, primeiro frame às 13:32:17.704Z.
Chegou a 1280×720 às 13:32:34.978Z (~17,3 s após primeiro frame).

Até **13:34:28Z**, após ~2 min de vídeo, não havia `meeting_video_ingress_gap`,
`meeting_remote_video_stall`, `meeting_remote_video_resumed`,
`meeting_remote_video_frame_expired` ou descarte de unidade vencida no jitter.
Havia somente um PLI inicial, sem reinício do decoder por recuperação.
As somas instrumentadas de descartes da fila comprimida e por dependência
H.264 eram zero. Janelas estabilizadas entregaram ~30 FPS, ~2,2–2,3 Mbps.

Última amostra: residência do jitter p50 **92,9 ms**, p95 **103,1 ms**,
p99 **106,0 ms**, máximo **108,0 ms**; pendência observada de 26 pacotes.
Uma janela do decoder às 13:34:13Z mediu p50 **1,29 ms**, p95 **2,23 ms**,
p99 **9,38 ms**, máximo **34,90 ms**; espera de fila p95 **0,238 ms**.
UI às 13:34:28Z: aplicação na fila p50 **0,131 ms**, p95 **9,31 ms**,
p99 **10,32 ms**, máximo **10,87 ms**. Nenhuma dessas medições é apresentação
física, GPU utilization ou glass-to-glass.

O transporte reportou perda cumulativa zero nessa amostra, RTT **291,4 ms** e
jitter RTP **0,3 ms**. A amostra pontual de recursos era ~18,1% da CPU total
(10 CPUs lógicas) e RSS ~443 MiB, com profiling ativo. Esses valores não são
comparações controladas antes/depois nem medem o custo exclusivo da mídia.

A ausência de pausa nesta janela impede validar em chamada real a transição
`action=validate_rtp_continuity`; ela passou nos testes e na compilação, mas o
cenário específico ainda precisa ocorrer na execução nova. Não declarar
resolvida a qualidade visual, a causa de pausas anteriores ou o envio a partir
dessa amostra de recepção. A percepção visual do operador continua pendente.
Nenhuma mudança adicional de código/build/reinício foi feita durante esta
observação.

### Chamada em execução com correção de identidade do cache — PID 76131

Run `a8d5c6be-9449-4517-a6d1-c4751288f71d`, log
`/tmp/superior-teams-profile-receive-presentation-2026-12-19.jsonl` e rotações
`.1`–`.5`. O executável foi criado às **11:15:15 -03**; a correção de identidade
do cache em `backend_calendar.rs` (Weak + `ptr_eq`, arquivo alterado às
10:40:06) já estava incluída nesta execução. O código do call pump alterado às
12:10:12 ainda não estava no binário em execução.

#### Propagação pelo app

Nas janelas recentes, o stream recebido e o decoder ficaram normalmente em
~30 FPS; a fila de decoder não descartou access units nas janelas analisadas.
Decodificação p50 por frame ficou perto de **1,2 ms**, conversão perto de
**0,1–0,2 ms**. Aplicar o frame à fila da view teve p50 perto de **0,1 ms**.
Idade publicação→seleção pela cena ficou tipicamente em **20–25 ms p50** e
**28–33 ms p95**; ocorreram outliers de aproximadamente 50–57 ms. A cena
selecionou em geral 145–151 imagens por janela de 5 s, com 0–19 seleções de
uma imagem anterior à conversão mais recente e zero seleções sem identidade
conhecida. Esses dados não indicam acúmulo contínuo no cache/UI, mas também não
medem fence da GPU, apresentação física, integridade dos pixels ou glass-to-glass.

O jitter buffer continua com profundidade nominal de **80 ms** e residência
medida de aproximadamente **100 ms p50 / 105–106 ms p95**. Esse é um piso
local relevante de latência no caminho recebido. Não foi reduzido aqui: esta
chamada também contém perdas de unidades H.264 cuja causa ainda precisa ser
separada do comportamento do receiver.

#### Interrupções confirmadas

Após recuperação em torno de 15:11Z, novas interrupções apareceram:

| Horário UTC | Unidade incompleta descartada | Recuperação observada |
|---|---|---|
| 15:19:10 | 1 timestamp, idade 301 ms, 11 pacotes removidos | PLI; decoder 24,6 FPS, 25 descartes dependentes em 15:19:12 |
| 15:20:19–20 | 3 timestamps, idade 300–302 ms, 10 pacotes cada | PLI; decoder 22,8 FPS, 32 descartes dependentes em 15:20:22 |
| 15:21:03 | 1 timestamp, idade 301 ms, 9 pacotes removidos | PLI; decoder 24,6 FPS, 25 descartes dependentes em 15:21:07 |
| 15:22:12 | 3 timestamps, idade 300–301 ms, 5–6 pacotes cada | PLI; decoder 24,2 FPS, 25 descartes dependentes em 15:22:13 |

Em cada caso o trabalho de decode permaneceu na ordem de **1–2 ms** por
frame. Nas janelas correspondentes, as esperas de evento/fila chegaram a
milissegundos ou dezenas de milissegundos, sem reproduzir o backlog de ~1,5 s
observado às 14:57Z. Portanto esses episódios não são explicados por um decoder
lento, nem por acúmulo sustentado na fila de UI. Os eventos provam que unidades
H.264 permaneceram incompletas no caminho local, foram descartadas pelo limite
de residência de 300 ms e desencadearam pedido de keyframe; não identificam
qual pacote faltou ou se a causa foi transporte, relay, RTX ou estado local do
jitter/depacketizer.

O `packets_lost` cumulativo do RTC permaneceu em **10** entre 15:18Z e 15:22Z,
apesar dos descartes H.264. Logo, os relatórios RTC desta build não confirmam
perda RTP nova durante esses episódios. O RTT do par variou aproximadamente
**250–372 ms**, com jitter RTP abaixo de 1 ms na maioria das amostras e pico de
13,9 ms às 15:20:04Z. RTT é ida e volta e não mede latência unidirecional.
Não houve `meeting_video_ingress_gap` nesses episódios, o que exclui apenas
lacunas longas de chegada detectáveis pelo observador, não lacunas de sequência
menores que o timeout nem fragmentos ausentes.

O evento de quadro remoto expirado acima de 2 s foi observado às 15:10:41Z em
um episódio anterior. Não voltou a ocorrer até 15:22:13Z, mas as quatro
recuperações curtas mais recentes confirmam que as pausas continuam. Ainda
falta correlacionar isso com o que foi visível para o participante nesta
execução. Microfone e câmera locais estavam desligados; esta evidência cobre
somente recepção.

#### Conclusão desta amostra

A correção Weak/`ptr_eq` está presente no executável desta chamada e a
instrumentação alcança conversão, aplicação à view e seleção da cena. Não há
sinal nas métricas de seleção de uma fila antiga crescendo indefinidamente;
fantasmas/pixels corrompidos não podem ser confirmados ou descartados sem
comparar pixels locais, e a apresentação física ainda não é medida. A regressão
mais clara continua sendo recuperação H.264 após unidades incompletas: o
receiver leva até 300 ms para descartá-las e depois perde frames dependentes
até chegar um keyframe, mesmo quando decode está rápido. Como `packets_lost`
não muda, a próxima correção de diagnóstico deve registrar lacunas de sequência
no instante de playout e completude/marker por timestamp antes de atribuir a
causa à rede ou mudar o jitter buffer.

### Feedback visual contradiz contadores e revisão do cache de imagens

O usuário relatou que a build PID 55004 ainda tem atraso, congelamentos,
desaparecimentos e fantasmas, com melhora pequena. Portanto, os ~30 FPS e os
contadores de descarte zero **não validam** qualidade ou apresentação contínua.
Capturas pontuais da janela em segundo plano repetiram uma imagem e relógio
02:11; ao ativar o aplicativo com `open`, ambos atualizaram (04:32 e outra
cena). Esse resultado pode ser renderização/captura de janela oculta e não
comprova o congelamento relatado. Não estimar atraso pela comparação dessas
capturas com o preview do Chrome.

Na revisão de `backend_calendar.rs`, o cache de conversão armazenava somente
`Arc::as_ptr(&frame) as usize`. O `Arc<MeetingVideoFrame>` era consumido pela
conversão, mas o cache mantinha apenas o número do endereço e o RenderImage.
Outra alocação pode reutilizar esse endereço e ser confundida com o frame
anterior, devolvendo RenderImage antigo. Trata-se de defeito de identidade de
cache demonstrável; sua frequência na chamada não era instrumentada.

Correção usa `Weak<MeetingVideoFrame>` e `Weak::ptr_eq`. O control block mantém
a identidade da alocação sem reter o buffer de pixels. As entradas continuam
limitadas aos participantes do snapshot corrente. Experimento sintético local
(`/tmp/superior-video-cache-identity-probe.rs`), 100.000 alocações distintas de
80 bytes: política antiga produziu **99.998 falsos acertos por endereço**;
política com Weak produziu **zero**. Isso não é benchmark nem medição de falsos
acertos no app em chamada.

Instrumentação DEV-only `meeting_video_presentation_window` correlaciona imagens
convertidas, aplicadas à view e selecionadas no palco, com idade desde a
publicação (p50/p95/p99/máximo). Guarda no máximo 64 streams e 16 identidades por
stream, remove registros inativos e usa try_lock para não bloquear a UI.
Contagens podem omitir amostras por contenção. Seleção da cena não é confirmação
de upload, fence GPU ou apresentação física; janelas ocultas também podem
reduzir renderizações legitimamente. Não coleta pixels ou grava conteúdo.

Bloqueios concorrentes de compilação corrigidos minimamente nesta rodada:
closure para construir o ícone por posição no Accordion (AnyElement movido),
variantes `Continue` atualizadas para `ContinueLoop`, e clone de `start_gen`
antes de movê-lo para callback de UI. Check com dev-profiling passou em
**23,56 s**. Ainda falta executar a nova build para medir a propagação até a
cena e validar visualmente a correção do cache. Os 16 testes de H.264/relógio
anteriores não cobrem esse cache e não foram declarados como validação dele.

Build com correção do cache e instrumentação de seleção passou em **1m16s**.
Fmt do desktop e `git diff --check` passaram; vendor sem alterações. Instância
ativa permanece PID 55004 com o binário anterior. Aguarda saída do operador
para reiniciar e validar o cache/propagação no palco. O problema visual continua
aberto; a reprodução sintética do cache não prova resolução do atraso, fantasmas
ou desaparecimentos da chamada real.

### Chamada de recepção prolongada — PID 76131, 19/12/2026

O PID 76131 continua ativo desde 11:15 local com o executável modificado às
11:15. A análise até 15:43:47Z cobre 12m47s após o início da amostra; houve
153 janelas de vídeo. As mudanças em `call/runtime.rs` (HTTP keepalive fora do
loop de eventos e medição de branches lentos) têm timestamp posterior ao
executável e não estão nesta instância. Portanto esta chamada não valida essas
mudanças.

Na maior parte da amostra, a entrada ficou em 30 FPS (mediana 30,0; mínimo
29,2), sem crescimento normal da fila do decoder. O jitter local reteve pacotes
por cerca de 100 ms (mediana p50 99,8 ms; mediana p95 105,4 ms) com alvo
configurado de 80 ms. A seleção de cena ocorreu tipicamente 22,7 ms após a
publicação (mediana p50), mas essa métrica termina na seleção da cena, antes do
upload/fence da GPU e da apresentação física.

Foram observados três episódios de recuperação:

| Horário UTC | Evidência do pipeline | Recuperação |
|---|---|---|
| 15:31:39 | Jitter descartou duas unidades H.264 com 301 ms, contendo 3 e 4 pacotes. Na janela seguinte, o decoder caiu a 24 FPS, descartou 27 frames dependentes, e o pico da fila de eventos chegou a 8. | PLI enviado; fluxo voltou a 30 FPS na janela subsequente. |
| 15:36:59 | A entrada permaneceu em 30 FPS, mas o decoder registrou 25,6 FPS, 21 descartes dependentes e pico de 9 na fila de eventos. | PLI enviado; fluxo voltou a 30 FPS na próxima janela. |
| 15:37:54 | 150 AUs entraram; apenas 73 foram decodificadas no intervalo (14,6 FPS), 77 dependentes foram descartadas. Espera p95 na fila de eventos: 1,708 s; máxima: 1,979 s; profundidade máxima: 59. O quadro remoto expirou aos 2,006 s, praticamente no mesmo instante do PLI. | A janela seguinte voltou a 30 FPS. |

O último episódio confirma acúmulo local antes do decoder e explica o
desaparecimento: o quadro velho expirou enquanto eventos de vídeo aguardavam
na fila da chamada. O decoder continuou rápido (mediana ~1,3 ms por quadro),
então decodificação lenta não explica essa pausa. Isso não identifica ainda
qual branch reteve o loop de eventos. O executável não possuía o novo evento
`meeting_video_call_pump_slow_step`, então não há evidência para atribuir o
bloqueio especificamente ao keepalive ou a outra operação.

Na janela de 12m47s, houve 125 descartes por dependência no total, concentrados
nos três episódios; o pico individual foi 77. O jitter teve latência p95 de
timeout em torno de 20,4 ms na mediana das janelas, sem atraso de timer que
corresponda ao episódio de 1,7 s. O máximo de residência de 298,6 ms e as duas
unidades expiradas em 15:31 ocorreram em uma falha distinta da fila de eventos
de 15:37. Os contadores RTC mantiveram `packets_lost=10` na amostra; isso não
descarta perdas abaixo da resolução desses relatórios. A correlação favorece
uma pausa de processamento local para 15:37, mas não prova que todos os
congelamentos tenham a mesma origem.

O processo reportou zero frames RTP de vídeo enviados, portanto esta sessão
valida somente recepção. Após o PID 76131 encerrar, foi compilada a revisão
atual com o keepalive fora do loop, medição de branches lentos e logs DEV-only
de motivo/seq/timestamp H.264 e do timestamp descartado no jitter. `cargo fmt`
e `cargo check --features dev-profiling --bin superior-teams-desktop` passaram;
o empacotamento terminou em 45,86 s. O bundle abriu como PID 35349 às 12:50:26,
com log em `/tmp/superior-teams-profile-pump-h264-2026-12-19.jsonl`. `strings`
confirmou os identificadores de diagnóstico no binário; ainda não houve
validação em chamada real desta revisão.
