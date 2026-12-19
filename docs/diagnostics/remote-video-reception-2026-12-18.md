# Auditoria da recepção de vídeo remoto — 18/12/2026

Estado: correções de integridade e recuperação foram ampliadas após reprodução ao vivo do congelamento. A nova build deve ser validada em outra chamada antes de considerar o problema resolvido.

## Evidência anterior

A captura fornecida mostra macroblocos e regiões com aparência de referências desatualizadas. A imagem isolada não identifica qual estágio os produziu. O log v7 registrou progressão 426×240 → 284×160 → 640×360 → 960×540 → 1280×720 entre 18:50:31Z e 18:50:48Z. Após a rampa, os intervalos medidos ficaram em aproximadamente 2,19–2,53 Mb/s (mediana 2,38). Os contadores RTP não medem descartes de unidades comprimidas na fila da aplicação. A instrumentação antiga registrava cada dimensão apenas uma vez; portanto não comprova ausência de retornos a dimensões anteriores. Correção: registrar transições, com limite por worker.

## Responsabilidades e fronteiras auditadas

| Estágio | Responsável / estado observado |
| --- | --- |
| Sinalização / SDP Teams | `meeting_protocol`, `meeting_sdp`, `meeting_call`; mapeiam slots, MID e sourceId. H.264 é o único codec de vídeo registrado neste caminho; Opus para áudio. |
| ICE / TURN / DTLS / SRTP / RTX | `webrtc` e `rtc` 0.21.3. RTX só funciona se houver payload/apt e associação SSRC negociados; não presumir que NACK implica RTX separado. |
| NACK / RR / TWCC | Interceptores padrão da RTC; preservar sua geração e processamento. TWCC depende de extmap/feedback negociados. Nenhum algoritmo próprio de congestionamento foi adicionado. |
| Jitter / reordenação / duplicatas | A biblioteca possui `JitterBufferBuilder`, mas `register_default_interceptors` não o instala. Agora integrado somente para vídeo, por SSRC, com 150 ms e 512 pacotes de limite; áudio preserva o caminho existente. Esse valor permite retransmissões apenas quando NACK + RTT cabem na janela; precisa de medição nas chamadas reais. |
| Depacketização | Código do desktop, `meeting_rtc/h264.rs`: single NAL / STAP-A / FU-A. Antes, resetar o acumulador em um gap permitia publicar a cauda do mesmo frame; a sequência era esquecida ao terminar cada frame. |
| Fila comprimida | Desktop → worker nativo. A fila tem 8 access units, correspondente à maior rajada observada nesta chamada, e deadline de 150 ms; unidades vencidas acionam recuperação e não são decodificadas como histórico. Não se deve confundir isso com descartar frames já decodificados. Até 8 MiB por unidade é o teto de segurança; 8 slots representam até 64 MiB por worker em entrada malformada extrema. |
| Decoder | Native Media Engine, porta `RealtimeVideoDecoder`; macOS: VideoToolbox síncrono, retenção de CVPixelBuffer, fila de saída limitada. Linux: adaptador existente de codecs; Windows retorna indisponível para esta porta de vídeo realtime, não validado nem implementado nesta rodada. |
| Pixels | macOS BGRA: lock read-only, stride nativo, cópia de cada linha útil para Vec próprio. NV12 tem planos/strides independentes e conversão existente; I420 valida dimensões de chroma e comprimento. Não foi encontrada aliasing de superfície nativa com os bytes do RenderImage. Isso é inspeção de código, não prova de ausência de races em todos os drivers. |
| Handoff / UI | `watch` mantém último frame por participante; conversão para RenderImage ocorre em `spawn_blocking`; geração da chamada é conferida antes de publicar na UI. Vec/Arc retêm dados completos imutáveis. |
| Upload / composição | GPUI 0.3.0: novo RenderImage com identidade própria por frame; atlas Metal valida região e pitch e envia região inteira. Vida útil de texturas e sincronização de GPU pertencem ao GPUI. Não foram alteradas dependências nem adicionadas texturas mutáveis compartilhadas. |

## Correções e evidências

1. **Frame parcial após perda:** preservar sequência entre frames, rejeitar todo timestamp afetado, ignorar duplicatas/atrasados sem apagar frame em andamento, validar STAP/FU e forbidden bit. Nos mesmos cinco testes isolados: código anterior 2 aprovados / 3 falhas; corrigido 5 aprovados / 0 falhas. A reprodução usa bytes sintéticos, não conteúdo de reunião.
2. **Referências inválidas após descarte:** cada unidade carrega sequência, geração de descontinuidade e SSRC. Worker interrompe dependentes, mantém SPS/PPS, aguarda IDR e recria decoder. Mudança de configuração em frame não IDR também espera recuperação. Deadline evita acumular frames comprimidos antigos. O último frame íntegro pode permanecer visível até expirar pela política existente.
3. **Recuperação:** PLI quando `nack pli` está negociado; se não estiver, FIR somente quando `ccm fir` está negociado. O SDP efetivamente negociado, indexado por MID e payload H.264, é a fonte de capacidades; `TrackRemote.codec()` pode retornar feedback vazio neste backend mesmo quando o SDP contém PLI/FIR. Falha da depacketização, lacuna na fila e silêncio RTP solicitam recuperação. O timeout de escrita RTCP é 200 ms; pedidos bem-sucedidos usam recuo progressivo de 1 a 4 s até chegar IDR. Confirmar envio e resposta do mixer Teams na nova chamada.
4. **Erro silencioso VideoToolbox:** comparar contagem de erros no callback síncrono antes/depois de decode e propagar `OutputCallback` pela porta existente. Submissão bem-sucedida não é prova de saída íntegra.

Nenhuma mudança de resolução ou bitrate máximo foi usada como correção nesta rodada. Os parâmetros da execução v7 já existentes foram preservados para permitir comparação.

## Diagnóstico local

Build `--features dev-profiling`, logs habilitados pelo mecanismo existente de profiling/meeting trace. Eventos: `meeting_video_receive_window` (unidades, FPS, bitrate, descarte da fila), `meeting_video_decode_window` (frames, FPS, descarte de dependentes e tempos acumulados de decode/conversão), `meeting_video_recovery` (resultado do PLI), dimensões publicadas e estatísticas RTP existentes. Tempos estão em microssegundos; comparar deltas na mesma janela, não misturar contadores cumulativos e instantâneos.

A/B por execução: `SUPERIOR_REMOTE_VIDEO_DECODER=software` pede `SoftwareOnly`; sem variável usa `PreferHardware`. Criação bem-sucedida e backend efetivo devem ser conferidos; preferência não comprova hardware. Comparação visual/A-B de streams reais ainda não executada.

**Stills são opt-in independente do profiling:** `SUPERIOR_REMOTE_VIDEO_SNAPSHOT_DIR=/caminho/local` habilita no máximo 32 PNGs por processo. Captura uma imagem por chave/estágio: `decoded` (mapeamento/cópia BGRA da superfície decodificada), `converted` (preview BGRA), `before-upload` (bytes completos antes de RenderImage). Não são gravados imagens nem vídeo por padrão. Em BGRA, os dois primeiros estágios não envolvem transformação de cor; uma cópia mapeada não equivale a um dump de memória GPU. O snapshot `before-upload` é uma amostra da apresentação da reunião, não identifica individualmente todas as tracks. Readback após composição final e latência exata de upload GPU não estão implementados; não atribuir essas medições a tempos CPU. Capturas I420/raw NV12 não são implementadas pelo helper PNG.

CPU/RAM são amostradas pelo profiler existente no processo; não atribuir seu consumo a uma única track. Uso/latência GPU por stream, NACKs/RTX por janela, corrupção detectada pelo decoder, fila em bytes e fps efetivamente apresentado ainda não têm cobertura completa.

## Validação e limites

### Congelamento reproduzido em 18/12/2026

Na instância PID 74487, o SDP de resposta continha `a=rtcp-fb:* nack pli` e `a=rtcp-fb:* ccm fir` para vídeo H.264. A leitura por `TrackRemote.codec()` registrou `feedback=[]` e desabilitou os pedidos de keyframe. O stream ainda entregava aproximadamente 30 access units/s, mas a fila de 5 unidades descartou até 3 em algumas janelas; a maior rajada observada foi de 8. O decoder então passou repetidamente para `waiting_for_idr=true`, chegou a produzir 0 frames por janelas de 5 s e a UI removeu o último frame após 2 s. Isso comprova uma causa local de congelamento: perda de referência por overflow sem pedido de keyframe reconhecido.

Mais tarde a mesma chamada registrou ICE `Disconnected` às 22:59:47Z e `Failed` às 23:00:13Z. A track fechou às 23:00:21Z, 33,7 s depois do último pacote. Portanto, o desaparecimento final também coincidiu com falha do transporte; não é correto atribuí-lo apenas ao decoder nem concluir que o participante desligou a câmera. O RTT do candidate pair variou aproximadamente entre 268 e 421 ms antes da queda.

A telemetria do jitter buffer registrou residência p50 entre 325 e 712 ms, apesar de configuração de 150 ms; esse valor é uma medição da cadeia antes da liberação, mas a diferença em relação à profundidade configurada ainda precisa de confirmação em uma nova chamada. Não foi reduzida a janela de retransmissão durante esta correção, pois o RTT observado excedeu 150 ms.

Correção aplicada para a nova build: feedback PLI/FIR passa a ser lido do SDP remoto por MID e payload H.264; a fila limitada passa a comportar 8 unidades, cobrindo a maior rajada observada. O deadline de 150 ms continua limitando a idade antes do decoder. Isso não comprova que o servidor responderá ao PLI nem evita uma futura queda ICE.

O check com `dev-profiling`, build e `remote_video_integrity` (11/11) passaram. A tentativa de executar o teste unitário novo foi bloqueada por erros preexistentes na suíte GPUI (`TestAppContext`, `VisualTestContext` e `run_test` ausentes em `ui/chat/chat_list_item.rs`); esse teste específico ainda não foi executado. A validação visual da nova build permanece pendente.

### Congelamento anterior em 18/12/2026

Na instância antiga PID 37547, uma janela do decoder registrou 1,3 FPS e 2.505 descartes dependentes às 22:10:51Z; às 22:10:56Z voltou para 30,3 FPS. O ingresso ainda entregava ~30 access units/s até 22:11:17Z, com até 26 descartes em uma janela de 5 s. A instrumentação antiga só escrevia a janela do decoder depois de frames decodificados; não permite saber se depois aguardava IDR ou deixou de consumir. O contador RTP parou de aumentar às 22:11:20Z (36.032 pacotes / 39.823.351 bytes) e ficou estável até 22:35:26Z, embora ICE/DTLS permanecessem conectados. A build antiga não logava o motivo de fechamento do track. Os dados apontam primeiro para congelamento depois da chegada RTP, seguido por silêncio RTP, mas não provam se a origem desligou a câmera ou se o servidor/caminho parou de transmitir. Após 2 s sem frame decodificado, a UI remove o último quadro e o tile parece desligado; isso não prova que o track remoto fechou.

O código atual acrescenta watchdog de 750 ms, reset do depacketizer após retomar RTP e logs para silêncio, retomada, fechamento de track e expiração do frame exibido. `cargo check` default e `dev-profiling`, `cargo build --features dev-profiling` passaram após ajustes mínimos dos bloqueios de compilação já presentes no workspace. `remote_video_integrity` passou 11/11 e `video_queue` 1/1. A build foi empacotada e aberta como PID 74487, com log em `/tmp/superior-teams-profile-video-freeze-2026-12-18.jsonl`; a validação real ainda aguarda ingresso na chamada.

Os testes de depacketização cobrem perda de fatia, perda entre frames, perda de FU seguida de slice, marker ausente, STAP inválido, FU inválido, duplicatas, atrasados e wrap. Eles não equivalem a chamada WebRTC completa com rede simulada, nem a validação de um codec real com referência perdida.

Pendentes: chamada real corrigida; comparação simultânea com cliente original; movimento intenso; várias câmeras; alternância repetida de câmera/layout/palco; soak; perda/jitter/banda simulados no transporte; A/B hardware/software; leitura após composição; execução nativa Windows/Linux; regressão de áudio e envio local. Não há aceite global dos critérios de qualidade enquanto essas evidências faltarem. Nenhuma conclusão de paridade multiplataforma é derivada da compilação macOS.

Referências de contrato: [RFC 6184 §5.8 e §8.5](https://www.rfc-editor.org/rfc/rfc6184.html), [RFC 4585 §6.3.1](https://www.rfc-editor.org/rfc/rfc4585.html). Fontes efetivamente auditadas: `webrtc`/`rtc`/`rtc-interceptor` 0.21.3 e GPUI 0.3.0 resolvidos no Cargo.lock, além dos adapters nativos locais.

### Resultado da execução anterior, antes do incidente de freeze

Os resultados abaixo são da revisão anterior do pipeline; não validam o watchdog nem o PID 74487.

- `cargo test --manifest-path crates/desktop/Cargo.toml --target-dir crates/target --test remote_video_integrity`: **11 aprovados, 0 falhas** (incluindo duplicata no meio de FU e tipo de fragmento inconsistente).
- `cargo check --manifest-path crates/desktop/Cargo.toml`: passou.
- `cargo check --manifest-path crates/desktop/Cargo.toml --target-dir crates/target --features dev-profiling`: passou, 10,55 s na verificação final incremental.
- `cargo build --manifest-path crates/desktop/Cargo.toml --target-dir crates/target --features dev-profiling`: passou, 42,35 s. Há warnings preexistentes; não foram aplicadas correções automáticas.
- `cargo fmt --manifest-path crates/desktop/Cargo.toml --check` e `git diff --check`: passaram. `git status --short vendor/`: vazio.
- Evidência local: `/tmp/superior-video-integrity-before/result.txt` e `/tmp/superior-video-integrity-after/result.txt` (comparação isolada dos cinco casos iniciais); `/tmp/superior-video-integrity-final.log` (11 casos); `/tmp/superior-video-final-check.log` e `/tmp/superior-video-audit-build.log`.
- A build corrigida foi empacotada e a instância foi reiniciada fora de chamada (PID 31762), com profiling ativo em `/tmp/superior-teams-profile-remote-integrity.jsonl`. O startup registrou amostras do processo; a validação visual em chamada ainda aguarda o ingresso do usuário. Nenhum teste nativo Windows/Linux ou A/B de decoder real foi executado; esses critérios permanecem abertos.
