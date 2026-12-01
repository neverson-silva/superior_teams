# Baseline de performance

## Estado atual

Não há números de baseline auditados para CPU, GPU, energia, RAM, latência ou estabilidade do app. A auditoria encontrou conversões/cópias de frames entre Rust e WebView, mas leitura de código não mede custo nem comprova que uma implementação futura será melhor.

O projeto atual possui relatórios/parâmetros de captura, mas essa evidência não constitui uma baseline comparável de ponta a ponta. O primeiro benchmark deve rodar no Mac disponível em cenários repetíveis e distinguir app atual de engine standalone.

## Cenários de comparação

1. Câmera local: preview sem efeito, preview com efeitos, encode local loopback.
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
