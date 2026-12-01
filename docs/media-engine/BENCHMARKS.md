# Plano de benchmarks da engine

## Objetivo

Comparar caminhos internos da engine e, quando existir uma implementação equivalente, comparar baseline do app. O benchmark mede custo real em hardware e não é substituído por teste unitário de conversão.

## Suites

| Suite | Fonte | Caminho coberto | Saídas |
|---|---|---|---|
| Frame microbench | Buffer sintético com formato/tamanho fixos | conversão, crop, resize, import, efeitos, queue | ns/frame, cópias, alocações e throughput |
| Codec loopback | padrão/sintético → encoder → decoder | profiles suportados, HW/software, bitrate e latência | tempo encode/decode, qualidade, drop, backend efetivo |
| Camera preview | dispositivo real | capture → import → compositor → present | FPS, capture→present, CPU/GPU/energia, copies |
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

## Linux e Windows

Os harnesses, asserts de contrato e casos de erro devem existir para os três backends. Testes comuns com fake devices podem rodar no Mac; nenhum teste fake afirma funcionamento de PipeWire, WGC ou D3D em hardware real. As suites específicas serão executadas manualmente em Linux/Windows quando as máquinas estiverem disponíveis, sem impedir progresso do engine enquanto isso; os relatórios ficam marcados como pendentes até a execução real.

## Publicação de resultado

Cada resultado inclui commit, configuração, OS/driver, capabilities escolhidas, log de fallback, número de repetições, dados brutos e síntese. Sem esses campos, o resultado é exploratório e não pode virar claim de performance.
