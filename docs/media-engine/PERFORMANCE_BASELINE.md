# Baseline de performance

## Estado atual

Não há números de baseline auditados para CPU, GPU, energia, RAM, latência ou estabilidade do app. A auditoria encontrou conversões/cópias de frames entre Rust e WebView, mas leitura de código não mede custo nem comprova que uma implementação futura será melhor.

Há uma execução exploratória headless da engine, mas ela não constitui uma baseline comparável de ponta a ponta. A primeira baseline auditada ainda exige repetições equivalentes, métricas complementares e separação entre engine standalone e app atual.

### Amostra exploratória atual — macOS

Em 02/12/2026, `camera-benchmark --warmup-seconds 3 --seconds 30` rodou no MacBook Pro (Apple M4, Mac16,1, macOS 27.2.1), câmera interna 1920×1080 NV12/8-bit BT.709 limited. Foram consumidos/importados/submetidos/concluídos 450 frames/command buffers em 30,001 s: aproximadamente 15 FPS, zero drops, rejects ou backpressure. O intervalo derivado dos PTS teve 66,664 ms de média e 66,67 ms no p95. O tempo GPU por command buffer teve média de 0,430 ms, p50 de 0,499 ms, p95 de 0,574 ms e máximo de 0,721 ms (450 amostras). CPU do processo: 5,83% de um core. RSS high-water: 124.665.856 bytes antes e depois. Metal reportou alocação device-wide de 148.717.568 bytes no início, pico amostrado de 157.073.408 bytes e 8.208.384 bytes após drenar o GPU; o recomendado de working set foi 19.069.665.280 bytes. Esses dados descrevem uma execução e o campo Metal pode incluir outros processos; não são claim de desempenho nem baseline repetível. O JSON bruto ficou fora do repositório em `/tmp/native-media-engine-camera-benchmark.json`.

Reprodução:

```sh
cargo run --bin media-engine-lab -- camera-benchmark --warmup-seconds 3 --seconds 30 --output /tmp/native-media-engine-camera-benchmark.json
```

O benchmark usa permissão de câmera já concedida, não abre janela e repete apenas falhas transitórias de inicialização por até três tentativas. Energia/termal, Instruments, stalls por estágio, capture→present, outras resoluções/formats e soak continuam sem medida.

## Cenários de comparação

1. Câmera local: pipeline headless capture→import→compute; preview visual opcional; encode local loopback.
2. Captura de tela/janela: fonte estática e movimento; áudio do sistema separado.
3. Vídeo recebido sintético: 1, 3 e 6 tiles, 720p/1080p, layouts visíveis/ocultos.
4. Sessão longa: pelo menos 30 min primeiro, depois soak prolongado definido pelo time.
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
