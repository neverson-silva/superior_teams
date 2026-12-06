# Baseline de performance

## Estado atual

Há uma baseline reproduzível **limitada ao Mac M4 + C920 1080p NV12 → Metal**, com três medições `release` e um soak `debug` de 30 minutos. Isso fecha a referência inicial dessa configuração da engine standalone; não mede o produto Tauri nem aprova compatibilidade/performance de todos os dispositivos, codecs e rotas.

### Amostra exploratória — Linux KDE + PipeWire, 05/12/2026

Três processos `release` no Fedora 45 x86_64 / Dell Inspiron 15 5510 / MX450 (driver 620.73.04) capturaram 100 frames cada da câmera integrada `/dev/video0` em 1280×720 YUYV. O fluxo executado foi V4L2 → Vulkan compute YUYV→NV12 → H.264 OpenH264 software encode/decode. Cada rodada decodificou 100/100 frames, sem drops nem fallback do compute. A mediana foi **12,06 s**, **8,29 FPS**, **25% de um core** e **344.884 KiB (336,8 MiB) de RSS máximo**.

Por rodada, a rota reportou 184.320.000 bytes lidos, empacotados e enviados por upload, e 138.240.000 bytes de readback. Nenhum dos 100 DMA-BUFs foi importado em cada execução: Intel e NVIDIA recusaram o formato/modifier negociado pela câmera. A aceleração H.264 por hardware também não abriu sessão neste host; o fallback OpenH264 foi o backend medido.

Esta é uma amostra exploratória, não uma meta aprovada. O harness não usou janela separada de warmup e não mediu captura→apresentação, latência acústica, energia, termal ou soak. Para repetir no mesmo host, gere o build release e execute três vezes:

```sh
/usr/bin/time -f 'elapsed=%e s user=%U s system=%S s cpu=%P max_rss=%M KiB' target/release/media-engine-lab camera-roundtrip --require-vulkan --frames 100 --seconds 30
```

Resultados completos: [run-41](evidence/linux/kde_wayland_pipewire/2026-12-05/run-41.json). A baseline Apple continua sendo a única configuração com limites de performance aprovados.

O laboratório agora tem benchmark Linux próprio, com warmup separado e relatório JSON. Em 05/12, uma rodada `release` com 1 s de warmup e 3 s medidos capturou 30 frames 1280×720 YUYV (~9,94 FPS), processou 30 por Vulkan compute e completou encode/decode OpenH264 30/30, sem drops ou fallback Vulkan. P50/P95: compute por frame **2,93/8,53 ms**; submissão do frame até drenagem do packet **19,76/30,31 ms**. CPU **18,88% de um core**, RSS máximo **333.152.256 bytes** (317,8 MiB). Foram medidos 55.296.000 bytes de source read, row-pack e upload cada, e 41.472.000 bytes de readback; cinco frames que já estavam na fila ao encerrar o warmup foram descartados antes do início da janela medida.

Reprodução no mesmo host: `cargo run --release --locked -p superiorteams-media-engine-lab -- camera-benchmark --warmup-seconds 3 --seconds 30 --require-vulkan --output /tmp/native-media-engine-linux-camera-benchmark.json`. O harness registra também motivo do fallback de hardware e intervalos de PTS; a rodada em [run-42](evidence/linux/kde_wayland_pipewire/2026-12-05/run-42.json) é exploratória, não fixa metas para Linux. O modo padrão mantém essa rota CPU para preservar comparabilidade; `--prefer-dma-buf` mede a rota direta quando o driver aceita o buffer.

### Rota direta DMA-BUF — verificação funcional, sem baseline de desempenho

Em 06/12/2026, o importador raw Vulkan abriu os buffers DMA-BUF da webcam como storage buffers na Intel Iris Xe e processou 30 frames de 1280×720 YUYV. A aplicação leu zero bytes de origem pela CPU, empacotou zero bytes e fez zero upload; o shader leu 55.296.000 bytes logicamente do DMA-BUF. O output NV12 foi lido de volta em 41.472.000 bytes para OpenH264 software, que codificou e decodificou 30/30 frames. Uma comparação física em um frame confirmou igualdade byte a byte com a rota explícita de upload ([run-12](evidence/linux/kde_wayland_pipewire/2026-12-06/run-12.json)).

O benchmark DMA-BUF-first completou 150/150 frames em 15,002 s (~10 FPS, taxa negociada pela câmera), sem drops nem recusas no compute Intel. A submissão compute teve p50/p95 de 2,624/3,174 ms; CPU foi 16,26% de um core e RSS máximo 213.708.800 bytes. O shader leu 276.480.000 bytes do DMA-BUF, sem CPU source read, row-pack ou upload; 207.360.000 bytes de NV12 foram lidos de volta para o encoder. O comando foi `cargo run --release --locked --offline -p superiorteams-media-engine-lab -- camera-benchmark --warmup-seconds 2 --seconds 15 --require-vulkan --prefer-dma-buf --output /tmp/native-media-engine-direct-camera-benchmark.json` ([run-15](evidence/linux/kde_wayland_pipewire/2026-12-06/run-15.json)).

A partir de [run-32](evidence/linux/kde_wayland_pipewire/2026-12-06/run-32.json), cada fase do benchmark retém no máximo 4096 valores em cada uma das quatro séries de latência (128 KiB no total) e 16 rótulos de formato. Warmup e medição juntos mantêm no máximo 256 KiB de amostras de latência, além de um buffer temporário de ordenação por resumo. Contagem, média, mínimo e máximo continuam exatos; p50/p95 são exatos até 4096 amostras e passam a estimativas por reservoir sampling depois desse limite.

Esta amostra mede a rota direta em uma janela curta, mas não é zero-copy ponta a ponta: o encoder acelerado não abre sessão neste host e a saída precisa de readback para OpenH264 software. Os valores caracterizam apenas esta câmera/driver/resolução e não são metas aprovadas de FPS, latência, CPU ou memória. A validação local completa após integrar a source PipeWire DMA-BUF passou com 235 testes, 27 integrações ignoradas, Clippy estrito, `cargo check` e build Release ([run-25](evidence/linux/kde_wayland_pipewire/2026-12-06/run-25.json)); CI hospedada permanece sem execução.

### Repetição em três rodadas — V4L2 DMA-BUF → Vulkan → H.264, 06/12/2026

Três execuções `release`, cada uma com 3 s de warmup e 15 s medidos, repetiram a câmera integrada em 1280×720 YUYV a 10 FPS negociados. Todas as 450 amostras foram capturadas, importadas diretamente como DMA-BUF `VkBuffer`, processadas pela Intel Iris Xe, codificadas e decodificadas via OpenH264; não houve drops, recusas, timestamps inválidos nem fallback Vulkan. A rota DMA-BUF leu 276.480.000 bytes por shader por rodada sem CPU source read, row-pack ou upload.

| Rodada | Vulkan compute p50/p95 | Submissão até packet p50/p95 | CPU de um core | RSS máximo |
|---|---:|---:|---:|---:|
| 1 | 2,187 / 3,213 ms | 11,972 / 31,435 ms | 14,33% | 264.097.792 B |
| 2 | 2,955 / 3,364 ms | 11,793 / 27,986 ms | 14,73% | 214.147.072 B |
| 3 | 1,765 / 2,309 ms | 8,560 / 28,974 ms | 12,47% | 213.364.736 B |

Em cada rodada, 207.360.000 bytes de NV12 foram lidos de volta à CPU e entregues ao encoder OpenH264. A repetição confirma a rota direta de entrada; não confirma zero-copy até o encoder. É uma medição exploratória, sem limites Linux aprovados, e não substitui soak prolongado nem captura→apresentação. Relatório: [run-86](evidence/linux/kde_wayland_pipewire/2026-12-06/run-86.json); JSONs brutos foram gerados em `/tmp/native-media-linux-camera-benchmark-01.json` a `-03.json`.

Run-90/91 acrescentou uma prova funcional de 2 frames na rota direta de câmera, com saída NV12 Vulkan exportada como DMA-BUF e sem readback do processor, e readback OpenH264 contado na entrada do encoder. Esse microteste valida o novo local da cópia, não mede throughput nem substitui as três rodadas run-86: estas foram executadas antes da saída nativa e reportaram a cópia no estágio do processor. Os números não são comparáveis como baseline. Energia/termal, stalls GPU por estágio e latência capture→present continuam sem medida. As métricas de memória Metal são device-wide e podem incluir outros processos.

### Gate inicial do MVP standalone — Mac M4 + C920

Estes limites são específicos da máquina/formato abaixo e não devem ser aplicados a Linux, Windows, outras câmeras ou a uma chamada RTC:

| Medida | Limite inicial | Base observada |
|---|---:|---:|
| FPS consumido em `release` | ≥ 23,5 FPS | 23,996–23,998 FPS nas três rodadas |
| P95 de compute Metal | ≤ 2 ms | 0,629–0,646 ms |
| CPU do processo | ≤ 15% de um core | 7,12–8,60% |
| RSS high-water | ≤ 192 MiB | 118–119 MiB |
| PTS inválido, rejeição/drop da fila AVFoundation, mudança de formato nativo, backpressure GPU (`release`, 10 s) | 0 | zero em todas as rodadas |
| Soak de 30 min | sem crash; sem drop/rejeição de captura, PTS inválido ou falha de stop; GPU backpressure ≤ 0,01% dos frames | aprovado no ensaio registrado abaixo; 2 eventos em 40.398 frames (0,00496%) |

Reavaliar estes limites quando mudar o hardware-alvo ou o pipeline. A aprovação não cobre outros formatos, áudio, tela, codec, consumo de energia/termal ou integração de chamada.

### Baseline repetível — C920 1920×1080 NV12, 04/12/2026

Três execuções `release` equivalentes no MacBook Pro Mac16,1 / Apple M4 / macOS 27.2.1, warmup de 3 s e janela medida de 10 s. Cada uma consumiu 240 frames (~24 FPS), sem rejeições, drops de fila, backpressure GPU, timestamps não monotônicos, mudança de formato nativo ou mudança do layout dos planos. Medianas: p95 de compute Metal **0,635 ms**, CPU **8,53% de um core**, RSS high-water **124.190.720 bytes** (118,39 MiB); PTS p95 **42 ms**.

Evidências brutas: [run 01](evidence/macos/engine-baseline/2026-12-04/c920-default-release-run-01.json), [run 02](evidence/macos/engine-baseline/2026-12-04/c920-default-release-run-02.json), [run 03](evidence/macos/engine-baseline/2026-12-04/c920-default-release-run-03.json).

### Soak — C920 1920×1080 NV12, 30 min, 04/12/2026

Uma execução `debug` do pipeline AVFoundation → `CVMetalTextureCache` → compute Metal consumiu **40.398 frames** em 1.800 s. Houve zero rejeições/drops da fila da câmera e zero PTS inválidos; dois eventos de backpressure GPU; p95 de compute **0,678 ms**; RSS high-water cresceu **14.123.008 bytes** entre o início e o fim da janela medida. O p95 dos intervalos PTS foi 66 ms, com máximo isolado de 632,7 ms. Metal reportou pico device-wide de 269.402.112 bytes, métrica que inclui alocações de outros processos.

Este ensaio valida estabilidade prolongada sob o perfil `debug`, não é a referência de desempenho `release`. O JSON original contou 224 desigualdades de `VideoFormat` inteiro, que inclui layout/stride por plano; esse contador não prova 224 mudanças de modo da C920. O benchmark foi corrigido depois para separar mudanças de formato nativo de layout. Evidências: [relatório do soak](evidence/macos/engine-baseline/2026-12-04/c920-default-soak-30min.json) e [amostras externas de RSS/CPU](evidence/macos/engine-baseline/2026-12-04/c920-soak-process-samples.csv).

### Baseline repetível — tela + áudio do sistema + playback, 04/12/2026

Três execuções independentes `release`, cada uma com dois ciclos consecutivos de 60 s no MacBook Pro Mac16,1 / Apple M4 / macOS 27.2.1. ScreenCaptureKit capturou o display externo ID 3 (3440×1440, 30 FPS solicitados) drenando frames nativos sem leitura dos pixels; CoreAudio capturou o process tap em 48 kHz estéreo e AudioQueue reproduziu em 44,1 kHz estéreo, com conversão interleaved pré-alocada. Um tom diagnóstico foi reproduzido nos primeiros 2 s de cada ciclo e silêncio no restante. Cada ciclo encerrou limpo e reabriu os três caminhos.

Nas seis janelas medidas (~60 s cada), a tela recebeu 1.753–1.758 amostras (29,216–29,300 FPS) e completou 1.753–1.757 frames (29,216–29,283 FPS); o tap entregou 5.168 blocos por ciclo e 5.167–5.168 foram convertidos; o pico do tom ficou em 0,149917–0,174030. O p95 do skew entre streams ficou em 16,469–16,517 ms. CPU ficou em 2,899–3,052% de um core; RSS high-water final ficou entre 29.310.976 e 29.343.744 bytes. Houve 2–3 underruns de playback até a janela inicial de 5 s e zero depois dela. Em todos os ciclos: zero timestamp fallback, frame descartado/rejeitado, overflow/starvation/falha de renderização de áudio ou playback; stop limpo.

Este é um **baseline observado**, não um gate aprovado. Ele cobre a entrega de frames e a coordenação temporal de tela/áudio/playback neste Mac; não processa pixels em Metal, não mede GPU, captura→present, latência acústica, energia/termal, áudio inteligível, outros dispositivos nem TCC revogado durante uma sessão ativa. Os underruns iniciais são registrados como comportamento medido, não ocultados por uma meta. Evidências: [release run 01](evidence/macos/screen-share-system-audio/2026-12-04/release-run-01.json), [release run 02](evidence/macos/screen-share-system-audio/2026-12-04/release-run-02.json), [release run 03](evidence/macos/screen-share-system-audio/2026-12-04/release-run-03.json).

### Amostra exploratória atual — macOS

Em 02/12/2026, `camera-benchmark --warmup-seconds 3 --seconds 30` rodou no MacBook Pro (Apple M4, Mac16,1, macOS 27.2.1), câmera interna 1920×1080 NV12/8-bit BT.709 limited. Foram consumidos/importados/submetidos/concluídos 450 frames/command buffers em 30,001 s: aproximadamente 15 FPS, zero drops, rejects ou backpressure. O intervalo derivado dos PTS teve 66,664 ms de média e 66,67 ms no p95. O tempo GPU por command buffer teve média de 0,430 ms, p50 de 0,499 ms, p95 de 0,574 ms e máximo de 0,721 ms (450 amostras). CPU do processo: 5,83% de um core. RSS high-water: 124.665.856 bytes antes e depois. Metal reportou alocação device-wide de 148.717.568 bytes no início, pico amostrado de 157.073.408 bytes e 8.208.384 bytes após drenar o GPU; o recomendado de working set foi 19.069.665.280 bytes. Esses dados descrevem uma execução e o campo Metal pode incluir outros processos; não são claim de desempenho nem baseline repetível. O JSON bruto ficou fora do repositório em `/tmp/native-media-engine-camera-benchmark.json`.

Reprodução:

```sh
cargo run --bin media-engine-lab -- camera-benchmark --warmup-seconds 3 --seconds 30 --output /tmp/native-media-engine-camera-benchmark.json
```

O benchmark usa permissão de câmera já concedida, não abre janela e repete apenas falhas transitórias de inicialização por até três tentativas. Energia/termal, Instruments, stalls por estágio, capture→present, outras resoluções/formats e soak continuam sem medida.

### Repetição exploratória — webcam C920

Em 02/12/2026 foram feitas três execuções equivalentes em build release, com warmup de 3 s e janela medida de 10 s, usando a webcam HD Pro Webcam C920 em NV12 1920×1080. O Mac foi o mesmo Mac16,1 / Apple M4 / macOS 27.2.1. Cada rodada processou 241, 240 e 240 frames, respectivamente, com 240 callbacks AVFoundation em cada rodada, zero rejeições, zero drops de fila, zero backpressure e nenhum PTS inválido. O p95 GPU foi 0,606 / 0,870 / 0,621 ms; a mediana das três rodadas foi 0,621 ms. CPU foi 5,18 / 6,50 / 5,95% de um core; mediana 5,95%. O pico amostrado de alocação Metal foi 300.957.696 / 272.793.600 / 294.699.008 bytes (mediana 294.699.008 bytes), com escopo device-wide. O RSS high-water após cada rodada ficou em 124.092.416 / 123.404.288 / 124.043.264 bytes; a métrica é high-water do processo, não pico durante a janela.

Os JSONs completos estão em [`evidence/macos/camera-benchmark/2026-12-02/`](evidence/macos/camera-benchmark/2026-12-02/). A repetição permite comparar esta configuração específica ao longo de mudanças futuras; ela não fecha uma baseline geral. Continua faltando medir preview/capture→present, perfis e resoluções adicionais, encode/decode, áudio, energia/termal, Instruments e sessões longas.

### Repetição histórica — C920 NV12 1920×1080, 03/12/2026

Em 03/12/2026, duas rodadas release com warmup de 3 s e janela medida de 10 s usaram a C920 em 1920×1080 NV12, sem forçar FPS. A fonte entregou aproximadamente 24 FPS nas duas: 240 frames consumidos por rodada, PTS monotônicos, zero rejeições, drops, backpressure ou overflow de liberação. O p95 de execução GPU foi 0,592 e 0,634 ms (mediana entre as duas rodadas: 0,613 ms); CPU foi 6,16% e 5,24% de um core (mediana: 5,70%); RSS high-water foi 124.223.488 e 124.239.872 bytes. O pico amostrado Metal device-wide foi 307.216.384 bytes nas duas rodadas; isso pode incluir outros processos. Estas amostras foram sucedidas pela série de três rodadas release de 04/12 acima. Evidências: [`c920-1080p-default-run-01.json`](evidence/macos/engine-baseline/2026-12-03/c920-1080p-default-run-01.json) e [`c920-1080p-default-run-02.json`](evidence/macos/engine-baseline/2026-12-03/c920-1080p-default-run-02.json).

Esta amostra ainda é exploratória: foram duas execuções equivalentes, não três, e não mede energia/termal, capture→present, memória ao longo de 30 min ou recuperação repetida. A terceira tentativa não iniciou: ao remover o monitor externo, a C920 também desapareceu do inventário AVFoundation, consistente com a webcam estar ligada pelo hub do monitor. Um pedido experimental de 30 FPS também não foi aceito com segurança; a faixa anunciada pela câmera contém `30.00003 FPS`, e o adapter exige correspondência exata do valor inteiro. Uma alteração temporária de tolerância permitiu chegar à configuração nativa, mas o processo terminou com exceção Objective-C não capturada; a alteração foi descartada. Não usar esse ensaio como validação de 30 FPS.

Uma sessão de soak de 30 min foi iniciada depois com a câmera integrada em 1080p30, mas cancelada após 419 s: o display já estava desligado, o inventário AVFoundation marcou a câmera como suspensa e o processo ficou aguardando frames. Nenhum JSON final foi produzido; a tentativa é inconclusiva e **não conta** para `QA-005/006` ([registro](evidence/macos/engine-baseline/2026-12-03/macbook-camera-1080p30-soak-attempt-01.json), [amostras do processo](evidence/macos/engine-baseline/2026-12-03/macbook-camera-1080p30-soak-attempt-01-process-samples.csv)). Repetir com a sessão macOS desbloqueada e a câmera entregando frames continuamente.

### Câmera YUYV single-tile — repetição exploratória

Três execuções release na C920 `640×480 yuvs`, com warmup de 3 s e janela de 10 s, processaram 300 frames cada (~30 FPS). Não houve rejeições, drops, backpressure ou PTS inválidos. O p95 GPU ficou entre 0,086 e 0,093 ms (mediana entre rodadas: 0,091 ms); CPU ficou entre 5,92% e 6,52% de um core (mediana: 6,19%). Esta configuração mede captura AVFoundation → importação `CVMetalTextureCache` → compute YUYV → textura BGRA privada, sem apresentação. Relatórios JSON: [`evidence/macos/camera-yuyv-benchmark/2026-12-02/`](evidence/macos/camera-yuyv-benchmark/2026-12-02/).

### Composição YUYV de duas tiles — timing GPU repetido

O teste físico opt-in `tests/macos/camera_yuyv_capture.rs` executou três rodadas release com 5 warmups e 100 amostras medidas por rodada. Cada composição de duas tiles `640×480 yuvs` numa textura BGRA privada `640×360` consumiu dois frames AVFoundation novos; sequência e timestamps aumentaram, e não houve drops de fila nem frames rejeitados. Os p50 foram 0,0708/0,0701/0,0740 ms; p95: 0,1127/0,0982/0,0940 ms; máximos: 0,3773/0,2163/0,2889 ms. A série mede execução GPU da composição com frames novos de uma câmera, mas não captura→compose latência, sincronização entre fontes independentes, apresentação, energia ou estabilidade prolongada. Evidências: [`evidence/macos/camera-yuyv-continuous-composition-benchmark/2026-12-02/`](evidence/macos/camera-yuyv-continuous-composition-benchmark/2026-12-02/).

## Cenários de comparação

1. Câmera local: pipeline headless capture→import→compute; preview visual opcional; encode local loopback.
2. Captura de tela/janela: fonte estática e movimento; áudio do sistema separado.
3. Vídeo recebido sintético: 1, 3 e 6 tiles, 720p/1080p, layouts visíveis/ocultos.
4. Sessão longa: pelo menos 30 min primeiro, depois soak prolongado definido pelo time. A C920 concluiu um soak headless de 30 min; preview com janela por 15 min continua como cenário distinto ([preview](evidence/macos/preview-window-lifecycle/2026-12-02/run-01.json), [soak C920](evidence/macos/engine-baseline/2026-12-04/c920-default-soak-30min.json)).
5. Dispositivo: iniciar/parar repetidamente, troca, hotplug, permissões revogadas e sleep/resume.

Cada cenário registra configuração exata: Mac modelo/SoC, macOS, resolução/refresh, câmera, GPU, formato, codec/profile/bitrate, número de streams, energia, resolução e build/commit.

## Métricas obrigatórias

- CPU por processo e por thread; tempo de callback de áudio e frames de vídeo.
- GPU: uso/tempo de encode/decode/compute/composição, memória alocada, device transfers.
- RSS e memória de vídeo, número de surfaces/textures/buffers, retenção após stop.
- Latência capture→preview, capture→encoder, decoder→present, áudio capture→playout.
- FPS ofertado/apresentado, drops antes/depois de codec, queue depth, jitter e A/V drift.
- Consumo de energia por cenário, média e pico; temperatura/throttling se disponível.
- `CPU copy`, `CPU readback`, GPU blit/import count e bytes estimados por frame.
- Tempo de inicialização, permissões, start/stop e recuperação.

## Ferramentas

No Mac, preparar Instruments (Time Profiler, Allocations, Metal System Trace) e ferramentas de energia disponíveis no sistema. Correlacionar eventos da engine por timestamp monotônico e build hash. Linux futuro: perf, Tracy e profiler Vulkan/VA-API; Windows futuro: ETW/Windows Performance Analyzer e ferramentas de GPU.

## Regras de comparação

- Mesmo hardware, resolução, codec/profile, FPS, bitrate, número de streams e duração.
- Rodar warmup e múltiplas amostras; registrar versão/driver e estado de energia.
- Separar medição da engine standalone da sessão Teams, pois signaling/relay e rede adicionam variância.
- Não combinar medição sintética de codec com chamada real como se fossem equivalentes.
- Publicar median, p95, máximo, dispersão e configurações; não selecionar apenas a melhor execução.
- Toda alegação de melhoria aponta para os logs brutos/artefato e protocolo de benchmark.

## Critério de sucesso

Para Mac M4 + C920 1080p NV12, usar os limites iniciais aprovados acima e repetir a série após mudanças no caminho de captura/importação/compute. Para outros dispositivos, codecs, áudio, tela, plataformas e chamada integrada, levantar baseline equivalente antes de aprovar metas próprias. Cada caminho GPU-first deve provar o backend ativo e medir latência/stutter, recursos e cópias/readbacks sob comparação equivalente. Se a medição mostrar caminho CPU melhor ou mais estável para um formato/driver, registrar exceção por capacidade.
