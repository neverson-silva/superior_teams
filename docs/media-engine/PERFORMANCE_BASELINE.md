# Baseline de performance

## Estado atual

Não há números de baseline auditados para CPU, GPU, energia, RAM, latência ou estabilidade do app. A auditoria encontrou conversões/cópias de frames entre Rust e WebView, mas leitura de código não mede custo nem comprova que uma implementação futura será melhor.

Há execuções exploratórias headless e séries repetidas de cenários específicos da engine, mas elas ainda não constituem uma baseline comparável de ponta a ponta. A primeira baseline auditada exige métricas complementares e separação entre engine standalone e app atual.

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

### Repetição atual — C920 NV12 1920×1080

Em 03/12/2026, duas rodadas release com warmup de 3 s e janela medida de 10 s usaram a C920 em 1920×1080 NV12, sem forçar FPS. A fonte entregou aproximadamente 24 FPS nas duas: 240 frames consumidos por rodada, PTS monotônicos, zero rejeições, drops, backpressure ou overflow de liberação. O p95 de execução GPU foi 0,592 e 0,634 ms (mediana entre as duas rodadas: 0,613 ms); CPU foi 6,16% e 5,24% de um core (mediana: 5,70%); RSS high-water foi 124.223.488 e 124.239.872 bytes. O pico amostrado Metal device-wide foi 307.216.384 bytes nas duas rodadas; isso pode incluir outros processos. Evidências: [`c920-1080p-default-run-01.json`](evidence/macos/engine-baseline/2026-12-03/c920-1080p-default-run-01.json) e [`c920-1080p-default-run-02.json`](evidence/macos/engine-baseline/2026-12-03/c920-1080p-default-run-02.json).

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
4. Sessão longa: pelo menos 30 min primeiro, depois soak prolongado definido pelo time. Existe um preview de 15 min ([evidência](evidence/macos/preview-window-lifecycle/2026-12-02/run-01.json)); ainda não satisfaz este critério.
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

Não fixar percentuais antes da baseline. Exigir que cada caminho GPU-first prove o backend ativo, não aumente latência/stutter e reduza uma medida relevante (CPU, energia, cópias/readbacks ou custo de frame) sob comparação equivalente. Se a medição mostrar caminho CPU melhor ou mais estável para um formato/driver, registrar exceção por capacidade.
