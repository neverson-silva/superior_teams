# Plano de benchmarks da engine

## Objetivo

Comparar caminhos internos da engine e, quando existir uma implementação equivalente, comparar baseline do app. O benchmark mede custo real em hardware e não é substituído por teste unitário de conversão.

## Suites

| Suite | Fonte | Caminho coberto | Saídas |
|---|---|---|---|
| Frame microbench | Buffer sintético com formato/tamanho fixos | conversão, crop, resize, import, efeitos, queue | ns/frame, cópias, alocações e throughput |
| Codec loopback | padrão/sintético → encoder → decoder | profiles suportados, HW/software, bitrate e latência | tempo encode/decode, qualidade, drop, backend efetivo |
| Camera pipeline headless | câmera autorizada | AVFoundation → CVPixelBuffer → CVMetalTextureCache → Metal compute | FPS/cadência PTS, tempos GPU, CPU, RSS, alocação Metal reportada, drops e backpressure |
| Preview visual opcional | dispositivo real | capture → import → compositor → present em `CAMetalLayer` | FPS e prova visual do caminho; não é requisito da engine nem equivalente ao benchmark headless |
| Screen capture | monitor/janela autorizada | portal/WGC/SCK/X11 → GPU → preview | latência, event rate, cópias, comportamento em resize |
| Audio latency | tone/loopback controlado | capture → AEC/NS/resample → output | latência p50/p95, underruns, CPU e drift |
| Multi-tile | streams sintéticos com contadores independentes | decode → scheduler → compositor | saturação por tile, drops e memória |
| Lifecycle soak | sessões locais repetidas/prolongadas | permission/hotplug/sleep/stop/restart | crescimento de handles/RAM, deadlocks, recovery |

## Parâmetros

- Vídeo: 640x360, 1280x720, 1920x1080 e, quando hardware permitir, 2560x1440/4K; 15/30/60 FPS; NV12, BGRA/RGBA, P010 quando aplicável.
- Áudio: 48 kHz, mono/estéreo, frame 10 ms como base, diversos buffer/quantum; loopback e microfone são relatados separadamente.
- Tiles: 1, 3, 6 e 9 streams sintéticos para caracterizar compositor/decoder; não afirmar capacidade de rede Teams com esse teste.
- Encoders: software e cada hardware backend que realmente inicializar; parâmetros negociados explicitamente.

## Execução no Mac disponível

Primeiro usar testes sintéticos e integrações locais da engine standalone. Depois usar câmera/microfone/tela reais, guardando o relatório de capabilities e logs. Comparação com app atual fica separada e só será feita quando a baseline puder ser reproduzida sem alterá-la.

O comando headless de câmera usa somente uma permissão AVFoundation já concedida; não pede nem reseta TCC e não abre janela:

```sh
cargo run --bin media-engine-lab -- camera-benchmark --warmup-seconds 3 --seconds 30 --output /tmp/native-media-engine-camera-benchmark.json
```

O startup repete falhas transitórias em até três tentativas, com espera de dois segundos, e exige receber um frame antes do warmup. O JSON inclui o modelo/CPU/OS, formato/timestamps da câmera, tentativas, FPS, drops, timings GPU por command buffer, tempo de CPU do processo, RSS high-water e `currentAllocatedSize`/recommended working set reportados pelo Metal. O campo Metal é device-wide e pode incluir alocações de outros processos. O RSS é high-water acumulado, não pico restrito ao intervalo. O cenário não apresenta frames; portanto não mede capture→present, energia ou stalls do GPU via Instruments.

Em 02/12/2026, uma execução exploratória de 30 s no MacBook Pro Apple M4 (macOS 27.2.1) processou 450 frames NV12 1920×1080, cerca de 15 FPS, sem drops/backpressure. Os 450 timings Metal tiveram média 0,430 ms e p95 0,574 ms; CPU foi 5,83% de um core e RSS high-water 124.665.856 bytes. Trata-se de uma única amostra com árvore de trabalho modificada; não é baseline comparativa. Repetições equivalentes, outros formatos/resoluções e soak continuam necessários.

## Linux e Windows

Os harnesses, asserts de contrato e casos de erro devem existir para os três backends. Testes comuns com fake devices podem rodar no Mac; nenhum teste fake afirma funcionamento de PipeWire, WGC ou D3D em hardware real. As suites específicas serão executadas manualmente em Linux/Windows quando as máquinas estiverem disponíveis, sem impedir progresso do engine enquanto isso; os relatórios ficam marcados como pendentes até a execução real.

## Publicação de resultado

Cada resultado inclui commit, configuração, OS/driver, capabilities escolhidas, log de fallback, número de repetições, dados brutos e síntese. Sem esses campos, o resultado é exploratório e não pode virar claim de performance.
