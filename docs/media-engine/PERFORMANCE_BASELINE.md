# Baseline de performance

## Estado atual

Há medições reproduzíveis no Mac M4 para C920 → Metal, C920 → VideoToolbox H.264 pelas rotas direta e com compute Metal, e cinco fluxos concorrentes com e sem compute. A configuração e o alcance de cada medição estão nas seções abaixo.

### Inicialização de câmera em chamada — otimização de sobreposição, 06/12/2026

`RtcMeeting::join` agora inicia o worker nativo de câmera antes de abrir o signaling; enquanto AVFoundation aquece, a aplicação abre signaling, resolve o alvo e prepara o peer RTC. A criação lazy do encoder VideoToolbox também ocorre antes da oferta final ser enviada. Falha de abertura/setup/signaling interrompe e aguarda o worker para liberar a câmera. O setup pré-join valida os efeitos antes de encerrar o preview, então uma configuração recusada preserva a sessão visual existente. A prévia local da chamada mostra agora o mesmo frame processado encaminhado ao encoder, incluindo o blur; a prévia do prejoin ainda mostra a câmera sem esse processamento.

No pré-join, o comando agora considera a câmera pronta assim que recebe o primeiro frame nativo, sem esperar a cópia de pixels, inferência Vision ou compute Metal do preview. A fila de captura dessa prévia foi reduzida para um frame, descartando conteúdo velho quando a apresentação atrasa. Isso deve reduzir espera percebida e latência acumulada, mas não foi medido; o tempo até o primeiro frame visível ainda precisa de validação manual. Se Vision/Metal falhar no processamento da prévia, o vídeo continua sem efeito e o worker tenta recriar a rota uma vez após dois segundos; se recuperar, a interface limpa o aviso. Esse retry também não foi validado manualmente.

Esta alteração não tem medição antes/depois de tempo até o primeiro pacote; não é evidência de redução quantificada. A câmera já foi aberta mais cedo no fluxo, e pode aquecer em paralelo à etapa final de signaling, mas o ganho depende de quanto tempo essa etapa dura. Captura→primeiro frame, primeiro frame→primeiro pacote, CPU, memória e comportamento ao ligar a câmera depois de entrar na reunião continuam sem medição nesta rodada. Nenhum teste físico foi executado.

Quando a câmera do prejoin e a câmera da reunião têm o mesmo `VideoSourceId`, a aplicação agora transfere o stream de frames nativos do worker de preview para o worker de encode, preservando a sessão AVFoundation já aquecida em vez de fechá-la e abrir outra. O canal de handoff tem capacidade 1 e descarta frames quando o encoder está atrasado; não há cópia de pixels nessa fronteira. O último frame já apresentado no prejoin é promovido a frame inicial da câmera da reunião, para a interface mostrar a imagem enquanto o encoder inicia. Se a origem não coincidir, a prévia é encerrada e a reunião abre uma captura própria. Em falha de setup após o handoff, o app aguarda o encerramento do stream transferido antes de reabrir a prévia. Esta otimização também não foi medida; a redução de tempo até a imagem inicial/primeiro pacote precisa de comparação manual no mesmo dispositivo.

O worker da reunião agora deixa o VideoToolbox negociar diretamente o formato nativo da câmera quando não há efeitos, em vez de pedir BGRA para todas as sessões de câmera. Ao ligar processamento, ele reabre o encoder com BGRA, necessário para a passagem Metal; ao desligar os efeitos, volta à rota nativa. A chave de reabertura inclui largura, altura e pixel format para renegociar quando o AVFoundation troca o modo mantendo a mesma geometria. Os resultados de 04/12 mostram que a rota direta NV12 já existe na engine, mas esta integração dinâmica da reunião ainda não foi medida; não atribuir a ela os números do benchmark do Lab.

O adapter macOS também agora limita os frames de câmera entregues ao consumidor à taxa pedida em `VideoCaptureRequest`, descartando frames intermediários pelo timestamp monotônico e sem reter fila adicional; ScreenCaptureKit continua usando a taxa nativa configurada na stream. Isso alinha carga de Vision/Metal e chamadas ao encoder com o FPS negociado pela sessão, em vez de processar todos os frames que uma câmera de FPS mais alto possa produzir. Não há ainda medição de câmera 60 FPS→30 FPS nesta máquina.

No fluxo integrado da reunião, a conversão e cópia de pixels para a prévia local da WebView agora ocorre em worker separado. A fila tem um único frame nativo e não bloqueia: se estiver ocupada, o preview mais novo é descartado. Para câmera, a submissão à fila também é limitada a aproximadamente 15 FPS; captura, processamento do adapter e envio ao encoder continuam no FPS da sessão. A prévia de compartilhamento de tela não tem limitador de FPS, mas sua conversão também fica fora do worker de captura/envio. As etapas Metal de conversão, composição e crop são submetidas pela mesma command queue sem esperar a conclusão individual; as superfícies intermediárias ficam retidas e somente o último estágio é aguardado antes de entregar o frame ao encoder ou preview. A mudança remove conversões CPU da thread de captura e sincronizações CPU/GPU entre stages, sem eliminar os dispatches nem as superfícies intermediárias. Ganho de latência/CPU e pressão do pool ainda não foram medidos em `release` nem validados visualmente sob carga.

Falhas ao abrir a rota BGRA, configurar processamento ou carregar a textura de fundo passam a reabrir o encoder pela rota direta e emitir um aviso recuperável; a trilha de vídeo continua enviando frames sem o efeito. Uma mudança de efeito, imagem ou formato permite tentar novamente. Esse fallback foi compilado, ainda precisa ser exercitado manualmente com uma falha real do adapter.

### Desfoque de fundo com Vision + Metal — implementação, 06/12/2026

O adapter macOS agora gera máscara de pessoa em formato R8 por Vision (`Fast`) num worker dedicado, com fila limitada a um frame. O encoder não espera pela inferência: usa a máscara mais recente e continua sem composição de fundo enquanto a primeira máscara ainda está sendo calculada. Novas inferências são limitadas a aproximadamente 15 Hz; a última máscara é mantida enquanto uma inferência nova executa, por até 500 ms, antes de reportar erro persistente. A primeira máscara tem tolerância de até cinco segundos para acomodar a inicialização fria do modelo Vision; a tolerância anterior de 1,5 s podia desativar o efeito antes de a inferência inicial terminar. O descarte do worker não bloqueia a câmera aguardando uma inferência síncrona em andamento: fecha o canal de entrada, e a thread libera o estado Vision ao terminar a chamada atual. Se a criação do worker falhar, o adapter tenta novamente após dois segundos. Se uma inferência falhar depois de iniciado, o encoder mantém o efeito configurado e segue tentando máscaras; uma máscara válida restaura automaticamente a composição, em vez de fixar a sessão na rota sem efeito. A prévia do prejoin também tenta recriar seu processador uma vez depois de erro. `VNDetectHumanRectanglesRequest` localiza a parte superior do corpo em aproximadamente 10 Hz e suaviza o recorte. O encoder preserva os objetos Vision e o estado temporal das máscaras/enquadramento ao mudar brilho ou foco suave; só os recria quando o respectivo efeito é ativado depois de estar desligado. Metal escreve conversão BGRA, composição do blur e crop em IOSurfaces limitadas antes do encoder, sem readback de pixels pela CPU antes da codificação. O encoder expõe uma referência retida ao último frame processado; durante a chamada, o app usa esse mesmo frame na prévia local da câmera, com conversão/cópia para a WebView limitada a aproximadamente 15 FPS. A prévia de compartilhamento de tela mantém sua taxa. O prejoin usa uma sessão `VideoPreviewProcessor` com pool BGRA limitado, Vision/Metal persistentes e processamento de blur, enquadramento, brilho e foco suave; ambas as prévias copiam pixels na fronteira para React/WebView. Os ports `VideoProcessingSettings`, `VideoPreviewProcessor` e `latest_processed_frame()` são neutros; não foi adicionada lógica nativa a Linux nem Windows.

Ainda não medido nem validado visualmente: tempo das requisições Vision, compute do blur/crop, custo/cópias do pool de preview, câmera→encoder p50/p95/p99, FPS entregue/drops, CPU, memória, energia, concorrência com microfone/tela, estabilidade do enquadramento, qualidade temporal da máscara e fallback em hardware sem Vision. Passagens compute adicionais, inferência de pessoas e retenção das máscaras adicionam custo; não presumir que o caminho é mais rápido ou que preserva a meta de FPS até medir no mesmo Mac e formato da baseline. Esta seção registra implementação, não um resultado de benchmark.

O `cargo check --offline` da engine e do backend Tauri passou nesta rodada; testes e app não foram executados. A compilação Metal isolada também não pôde ser feita: `xcrun metal` informou que o componente Metal Toolchain do Xcode não está instalado neste Mac. A validação de sintaxe/runtime dos novos kernels Metal permanece pendente até o usuário testar ou disponibilizar essa ferramenta.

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

### C920 → VideoToolbox H.264 Main no Mac M4, 04/12/2026

O comparativo usa a mesma C920 1920×1080, NV12 `420v`, cerca de 24 FPS, macOS 27.2.1, H.264 Main por hardware, alvo de 4 Mbit/s e intervalo máximo de 60 frames entre keyframes. Foram três execuções intercaladas por rota e por build, com 3 s de aquecimento e 10 s de medição. Cada execução abriu uma sessão nova, individual, sem tela ou áudio e com o Mac na alimentação AC. A cena foi a do ambiente durante a medição.

Reprodução a partir de `crates/native-media-engine/`:

```sh
cargo build --release --bin media-engine-lab
target/release/media-engine-lab camera-benchmark \
  --device-id 0x3112000046d082d --encode-fps 24 --encode-route auto \
  --warmup-seconds 3 --seconds 10 --output /tmp/c920-encode-auto.json
```

Use `--encode-route metal` para exigir BGRA e repetir o perfil com transformação. A execução anterior foi compilada com o mesmo benchmark e a implementação anterior do adapter. Ela usou `--encode-route direct` para a rota NV12 direta e `--encode-route metal` para o pool BGRA. O checkout-base foi `995ea59`. [JSONs das execuções](evidence/macos/camera-encode/2026-12-04/)

A latência parte do PTS AVFoundation convertido para o relógio host. O benchmark registra quando o Lab retira o frame, chama o encoder e observa o pacote codificado. O último estágio inclui o polling do Lab de 1 ms. O tempo entre retirada e submissão inclui importação, aquisição do pool e espera por Metal. O tempo GPU usa os timestamps do command buffer concluído. CPU mede o processo do Lab em unidades de um core, RSS é o maior valor observado pelo sistema no processo e a ocupação das filas é amostrada pelo Lab.

Na rota direta, a engine entrega o IOSurface recebido ao VideoToolbox. A rota Metal escreve um BGRA no pool do próprio encoder, com até oito leases, e reutiliza o dicionário do limite de alocação durante a sessão. As duas rotas têm zero cópias e zero readbacks explícitos de pixels na engine. A contagem de leases e o tamanho lógico dos pixels escritos pelo shader descrevem o trabalho da engine. Cópias e novas alocações internas do driver ou do VideoToolbox requerem profiling separado. [Documentação da Apple sobre o pool](https://developer.apple.com/documentation/videotoolbox/vtcompressionsessiongetpixelbufferpool(_:))

As tabelas trazem a mediana das três execuções por configuração. Cada célula de latência contém p50 / p95 / p99 em ms.

| Medida | Direta antes | Direta automática depois | Metal antes | Metal depois |
|---|---:|---:|---:|---:|
| Captura → retirada da fila | 68,996 / 86,610 / 88,185 | 68,754 / 86,668 / 88,859 | 68,646 / 86,379 / 88,941 | 68,398 / 86,098 / 88,986 |
| Captura → chamada ao encoder | 68,998 / 86,611 / 88,186 | 68,756 / 86,670 / 88,861 | 69,983 / 87,954 / 90,911 | 69,784 / 87,803 / 90,751 |
| Captura → pacote observado | 78,971 / 97,634 / 99,514 | 79,106 / 97,739 / 100,605 | 81,640 / 100,603 / 104,658 | 81,040 / 99,982 / 103,930 |
| Retirada da fila → entrada do encoder, cronômetro de processamento | 0,0003 / 0,0005 / 0,0005 | 0,0003 / 0,0004 / 0,0006 | 1,500 / 2,021 / 2,254 | 1,426 / 1,979 / 2,601 |
| Execução exclusiva de compute Metal | — | — | 0,505 / 0,632 / 0,968 | 0,493 / 0,645 / 0,754 |

| Medida | Direta antes | Direta automática depois | Metal antes | Metal depois |
|---|---:|---:|---:|---:|
| CPU, % de um core | 4,115 | 4,026 | 6,701 | 6,186 |
| Pico RSS do processo, MiB | 128,81 | 128,33 | 129,66 | 129,48 |
| FPS entregue | 23,998 | 23,999 | 23,999 | 23,998 |
| Pico amostrado de fila de captura / pacotes / frames aguardando pacote, máximo das rodadas | 1 / 1 / 1 | 1 / 1 / 1 | 1 / 1 / 2 | 1 / 1 / 1 |
| Conversões GPU / aquisições de lease por janela | 0 / 0 | 0 / 0 | 240 / 240 | 240–241 / 240–241 |
| Construções do dicionário de limite durante a janela medida | 0 | 0 | 240 | 0 |

Todas as rodadas entregaram um pacote por frame submetido, sem drops contabilizados de câmera/encoder, fila cheia, rejeições ou fallback de timestamps. Na rota Metal, a CPU mediana caiu 7,7%, com intervalos sobrepostos entre as rodadas. O p95 até o pacote caiu 0,62 ms, enquanto o p99 do processamento entre retirada e envio subiu de 2,25 para 2,60 ms. O RSS mudou pouco. Na rota direta a latência ficou na mesma faixa. Para a C920 1080p, o modo automático preserva NV12 e evita cerca de 240 conversões e 1,99 GB de escrita lógica BGRA em 10 s em relação à rota convertida. A janela costuma chegar a 86 ms de p95 antes de o Lab retirar o frame da fila. O próximo profiling precisa separar entrega da câmera, entrada do callback e espera na fila.

O benchmark original de captura → compute foi reproduzido separadamente e ficou dentro dos limites aprovados para ele. Entregou 24,00 FPS, compute p95 de 0,588 ms, CPU de 7,27% de um core, pico RSS de 117,48 MiB e zero erros, drops ou backpressure. O benchmark com codec tem referência própria e ainda carece de limites aprovados para latência e recursos. Energia, qualidade perceptual, calibração de exposição, uso de GPU pelo encoder e transferências internas continuam sem medição. Equivalentes de desempenho de Linux e Windows ficam como TODO para execuções nativas futuras. [Reprodução do gate câmera → compute](evidence/macos/camera-encode/2026-12-04/reference-camera-metal.json)

Na mudança de modo da C920, YUYV 640×480 entregou 300 pacotes em 10 s em ambas as rotas. O modo automático negociou envio direto, com 5,74% de CPU. O modo BGRA usou 5,91% e fez 300 conversões Metal. Após fechar as sessões, a reabertura em NV12 1920×1080 entregou 240 pacotes pela rota direta. O teste de reconfiguração no mesmo processo validou geometria e FPS novos, rejeição de frame antigo, stop idempotente e retorno de lease após alcançar o limite do pool. [YUYV direto](evidence/macos/camera-encode/2026-12-04/validation-yuyv-auto.json), [YUYV com Metal](evidence/macos/camera-encode/2026-12-04/validation-yuyv-metal.json), [NV12 reaberto](evidence/macos/camera-encode/2026-12-04/validation-nv12-reopened.json), [testes de sessão e câmera](evidence/macos/camera-encode/2026-12-04/validation-tests.txt).

### Soak — C920 1920×1080 NV12, 30 min, 04/12/2026

Uma execução `debug` do pipeline AVFoundation → `CVMetalTextureCache` → compute Metal consumiu **40.398 frames** em 1.800 s. Houve zero rejeições/drops da fila da câmera e zero PTS inválidos; dois eventos de backpressure GPU; p95 de compute **0,678 ms**; RSS high-water cresceu **14.123.008 bytes** entre o início e o fim da janela medida. O p95 dos intervalos PTS foi 66 ms, com máximo isolado de 632,7 ms. Metal reportou pico device-wide de 269.402.112 bytes, métrica que inclui alocações de outros processos.

Este ensaio valida estabilidade prolongada sob o perfil `debug`, não é a referência de desempenho `release`. O JSON original contou 224 desigualdades de `VideoFormat` inteiro, que inclui layout/stride por plano; esse contador não prova 224 mudanças de modo da C920. O benchmark foi corrigido depois para separar mudanças de formato nativo de layout. Evidências: [relatório do soak](evidence/macos/engine-baseline/2026-12-04/c920-default-soak-30min.json) e [amostras externas de RSS/CPU](evidence/macos/engine-baseline/2026-12-04/c920-soak-process-samples.csv).

### Baseline repetível — tela + áudio do sistema + playback, 04/12/2026

Três execuções independentes `release`, cada uma com dois ciclos consecutivos de 60 s no MacBook Pro Mac16,1 / Apple M4 / macOS 27.2.1. ScreenCaptureKit capturou o display externo ID 3 (3440×1440, 30 FPS solicitados) drenando frames nativos sem leitura dos pixels; CoreAudio capturou o process tap em 48 kHz estéreo e AudioQueue reproduziu em 44,1 kHz estéreo, com conversão interleaved pré-alocada. Um tom diagnóstico foi reproduzido nos primeiros 2 s de cada ciclo e silêncio no restante. Cada ciclo encerrou limpo e reabriu os três caminhos.

Nas seis janelas medidas (~60 s cada), a tela recebeu 1.753–1.758 amostras (29,216–29,300 FPS) e completou 1.753–1.757 frames (29,216–29,283 FPS); o tap entregou 5.168 blocos por ciclo e 5.167–5.168 foram convertidos; o pico do tom ficou em 0,149917–0,174030. O p95 do skew entre streams ficou em 16,469–16,517 ms. CPU ficou em 2,899–3,052% de um core; RSS high-water final ficou entre 29.310.976 e 29.343.744 bytes. Houve 2–3 underruns de playback até a janela inicial de 5 s e zero depois dela. Em todos os ciclos: zero timestamp fallback, frame descartado/rejeitado, overflow/starvation/falha de renderização de áudio ou playback; stop limpo.

Este é um **baseline observado**, não um gate aprovado. Ele cobre a entrega de frames e a coordenação temporal de tela/áudio/playback neste Mac; não processa pixels em Metal, não mede GPU, captura→present, latência acústica, energia/termal, áudio inteligível, outros dispositivos nem TCC revogado durante uma sessão ativa. Os underruns iniciais são registrados como comportamento medido, não ocultados por uma meta. Evidências: [release run 01](evidence/macos/screen-share-system-audio/2026-12-04/release-run-01.json), [release run 02](evidence/macos/screen-share-system-audio/2026-12-04/release-run-02.json), [release run 03](evidence/macos/screen-share-system-audio/2026-12-04/release-run-03.json).

### Gate inicial — cinco fluxos concorrentes, Mac M4 + C920 + display externo

Os limites abaixo foram aprovados como **gate inicial apenas para este host e configuração**: C920 externa, microfone e saída padrão do MacBook Pro, display externo 3440×1440, ScreenCaptureKit, CoreAudio e AudioQueue. Não representam um requisito universal do MVP, de outras câmeras/displays nem de chamada RTC.

| Medida | Limite inicial | Base observada em seis ciclos |
|---|---:|---:|
| Câmera C920 durante a janela medida | ≥ 23,5 FPS | 24,083–24,133 FPS |
| Frames completos de tela | ≥ 29,0 FPS | 29,200–29,233 FPS |
| P95 do skew câmera/microfone/áudio do sistema contra tela | ≤ 25 ms | 13,509–17,408 ms |
| CPU do processo | ≤ 10% de um core | 5,821–6,095% |
| RSS high-water | ≤ 192 MiB | 128,2–130,3 MiB |
| Drops/rejeições/overflows/starvation/falhas durante a janela estável; underruns de playback após warmup | 0 | zero em todos os seis ciclos |
| Warmup de 5 s | no máximo 1 frame de câmera substituído antes da medição; até 16 starvations do microfone e até 10 underruns de playback; depois, zero underruns | máximo observado: 1, 13 e 9; zero underruns após warmup |
| Stop e reopen | dois ciclos por execução, sem erro de cleanup | aprovado nas três execuções |

O teste manteve câmera e tela como surfaces GPU nativas sem leitura de pixels pela CPU; a tela foi drenada, sem processamento ou apresentação Metal. Nesta configuração, captura e playback negociaram 48 kHz, então o conversor não foi necessário; a conversão 48 kHz estéreo → 44,1 kHz estéreo foi exercitada no fluxo integrado anterior descrito acima. O microfone interno entregou blocos, mas os agregados de pico e RMS ficaram em zero nestes seis ciclos; o teste combinado, portanto, não comprova sinal acústico. O loopback acústico físico está coberto separadamente em `TEST_MATRIX.md`.

Esta aprovação e o soak abaixo são específicos do host e não cobrem GPU/composição/apresentação no fluxo combinado, latência acústica ou revogação TCC ativa. O gate de GPU do pipeline C920 permanece separado. Evidências das três execuções curtas: [run 01](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-release-run-01.json), [run 02](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-release-run-02.json), [run 03](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-release-run-03.json).

### Baseline repetível com compute Metal — cinco fluxos, 04/12/2026

Três execuções `release`, cada uma com dois ciclos medidos de 60 s, submeteram câmera C920 1080p NV12 e display externo 3440×1440 a compute Metal NV12→BGRA, mantendo microfone, process tap de áudio do sistema e playback ativos. As surfaces permaneceram nativas até a GPU; não houve readback de pixels pela CPU. Os seis ciclos encerraram limpos. O playback alternou entre 44,1 kHz estéreo e 16 kHz mono, exercitando conversão a partir do tap de 48 kHz estéreo.

| Medida | Faixa observada em seis ciclos |
|---|---:|
| FPS da C920 durante a janela medida | 23,750–24,133 |
| FPS de frames completos da tela | 21,400–29,350 |
| Skew P95 da fonte mais próxima contra tela | 16,867–29,575 ms |
| Tempo compute Metal p50 / p95 / máximo | 0,5746–0,9213 / 1,1565–1,2195 / 2,1812–4,1002 ms |
| CPU do processo | 10,405–11,660% de um core |
| RSS high-water final | 127,8–137,0 MiB |
| Drops de câmera/tela, backpressure Metal e underruns de playback após 5 s | 0 em todos os ciclos |

Isto é uma referência medida, **não um gate aprovado**. O conteúdo da tela não foi controlado como carga visual constante, e a variação de frames completos/skew não aprova sincronização sob movimento contínuo. A CPU ficou acima do limite de 10% definido para o perfil anterior de cinco fluxos sem compute; esse limite não foi transferido para este perfil GPU. Também não houve apresentação da saída em `CAMetalLayer`, medição captura→present, energia/termal ou TCC revogado durante streams ativos. Evidências: [release run 01](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-metal-release-run-01.json), [release run 02](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-metal-release-run-02.json), [release run 03](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-metal-release-run-03.json).

### Soak combinado — cinco fluxos, 30 min, 04/12/2026

Uma execução `release` manteve C920, microfone, ScreenCaptureKit, process tap e AudioQueue ativos por dois ciclos de 900 s, com stop/reopen entre eles (1.800 s medidos). Ambos passaram sem crash; não houve drop/rejeição de câmera ou tela, overflow, starvation/falha de renderização, falha de áudio ou underrun de playback após os primeiros 5 s. A câmera entregou 24,007–24,009 FPS; a tela completou 29,190–29,193 FPS; o maior skew p95 entre as três fontes de mídia e tela foi 16,464 ms; CPU foi 5,308–5,414% de um core. O RSS high-water final foi 137.297.920 bytes (130,91 MiB), aumento de 3.096.576 bytes (2,95 MiB) entre os fins dos dois ciclos. No warmup, houve 14 e 10 starvations iniciais do microfone e 9 e 7 underruns de playback; os contadores após 5 s permaneceram estáveis. O microfone entregou blocos em 48 kHz mono, mas pico/RMS foram zero, portanto o soak não prova sinal acústico.

O teste reteve as surfaces nativas de câmera/tela sem readback CPU; não executou processamento Metal nem apresentação dos pixels de tela. Durante a execução, `caffeinate -di` manteve o Mac e o display ativos. Para repetir a janela de 30 min:

```sh
caffeinate -di env SUPERIORTEAMS_CONCURRENT_MEDIA_CYCLE_SECONDS=900 \
  SUPERIORTEAMS_SHOW_HARDWARE_TEST_OUTPUT=1 \
  cargo test --release --test macos_screen_share_system_audio \
  concurrent_camera_microphone_screen_and_system_audio_recover \
  -- --ignored --exact --nocapture
```

Evidência bruta: [soak concorrente de 30 min](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-soak-30min.json). Este resultado fecha o soak prolongado de captura/drenagem nesta configuração. A recuperação conjunta após hotplug físico de display passou em ensaio separado ([evidência](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-display-hotplug-run-01.json)); revogação TCC em streams ativas continua em avaliação.

### Soak combinado com compute Metal — cinco fluxos, 30 min, 04/12/2026

Uma execução `release` manteve C920, microfone, ScreenCaptureKit, process tap e AudioQueue ativos por dois ciclos de 900 s, com stop/reopen entre ciclos. Em paralelo, câmera e tela permaneceram como surfaces GPU nativas, foram importadas pelos services da engine e submetidas ao compute Metal NV12 → BGRA, sem readback de pixels pela CPU. O teste limitou a três submissões Metal em voo e registrou cada conclusão e backpressure. Ambos os ciclos passaram e finalizaram com cleanup limpo.

| Medida | Ciclo 1 | Ciclo 2 |
|---|---:|---:|
| C920 durante a janela medida | 24,006 FPS | 24,007 FPS |
| Frames de tela recebidos / completos | 21,362 / 6,862 FPS | 29,099 / 16,983 FPS |
| Dispatches compute Metal | 27.772 | 36.883 |
| Tempo GPU p50 / p95 / máximo | 0,4405 / 1,1056 / 2,3213 ms | 0,5214 / 1,1510 / 2,3190 ms |
| Backpressure do limite de três submissões | 0 | 1 (0,00155% das tentativas) |
| CPU do processo | 7,389% de um core | 8,889% de um core |
| RSS high-water ao fim do ciclo | 133.169.152 B | 143.900.672 B |

Nos dois ciclos não houve drop/rejeição de câmera ou tela, starvation/overflow/falha de microfone, overflow/starvation/falha do tap/áudio, nem underrun de playback após a janela inicial de 5 s. A fila do microfone usada pelo ensaio tinha capacidade 16; isso é configuração de teste, não mudança do contrato padrão do adapter. Foram observados 11 e 2 underruns de playback até o marco de 5 s, e zero depois desse marco. O microfone teve RMS não nulo, mas isso não comprova fala inteligível. O teste cobriu a tela externa 3440×1440.

As taxas de frames completos da tela variaram com o conteúdo capturado. O p95 de skew câmera/tela foi 23.070,674 ms no primeiro ciclo e 111,095 ms no segundo; portanto, esta execução não aprova um limite de sincronização nem serve de baseline para uma tela com conteúdo dinâmico constante. Ela aprova somente o soak de processamento Metal concorrente e o lifecycle/cleanup nesta configuração. O teste submeteu compute e verificou as saídas BGRA; **não apresentou a saída numa `CAMetalLayer`**. Apresentação integrada não pertence ao gate de captura/drenagem do MVP standalone. O efeito de revogar TCC com câmera/tela em sessão já aberta foi testado separadamente: o processo manteve a sessão autorizada, enquanto processos novos foram negados; o resultado está registrado em `PLATFORM_CHECKLIST.md` e não fica pendente por falta de medição. A recuperação após perda do display durante os cinco fluxos passou separadamente, com câmera/microfone/tap ativos e restart de tela/áudio limpo ([evidência](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-display-hotplug-run-01.json)).

Para repetir, configure `SUPERIORTEAMS_CONCURRENT_MEDIA_EVIDENCE_PATH` com um destino gravável e execute:

```sh
caffeinate -di env \
  SUPERIORTEAMS_CONCURRENT_MEDIA_CYCLE_SECONDS=900 \
  SUPERIORTEAMS_CONCURRENT_MEDIA_EVIDENCE_PATH=/tmp/concurrent-metal-soak-30min.json \
  SUPERIORTEAMS_SHOW_HARDWARE_TEST_OUTPUT=1 \
  cargo test --release --test macos_screen_share_system_audio \
  concurrent_camera_microphone_screen_and_system_audio_recover \
  -- --ignored --exact --nocapture
```

Evidência bruta: [soak concorrente com compute Metal](evidence/macos/screen-share-system-audio/2026-12-04/concurrent-metal-soak-30min.json).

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

### Latência, callbacks e ocupação em conteúdo estático e animado — 04/12/2026

Para expor espera em filas e custo nas fronteiras nativas, o teste concorrente passou a coletar histogramas de callback com clock host, percentis de entrega da captura até a retirada pela API local e amostras de ocupação das filas. A instrumentação é limitada e usa bins de 1 µs até 64 µs, com um bin de overflow; os p95 de callback abaixo incluem o custo do callback medido, não são latência ponta a ponta. A configuração é um MacBook Pro Mac16,1 / Apple M4 / macOS 27.2.1, C920, microfone e alto-falantes integrados, display interno 1512×982, process tap e playback em 48 kHz. São duas janelas de 60 s por execução, com stop/reopen entre ciclos, em `release`. Diferentemente da baseline histórica do monitor externo, a C920 entregou cerca de 15,05–15,08 FPS nesta configuração, apesar do modo de 20 FPS solicitado; não use este ensaio para comparar throughput da câmera com os seis ciclos externos a 24 FPS.

| Conteúdo capturado | Câmera FPS | Tela recebida / completa FPS | p50 / p95 / p99 câmera→retirada | p50 / p95 / p99 tela→retirada | CPU / RSS high-water final | Integridade medida |
|---|---:|---:|---:|---:|---:|---|
| Estático, ciclo 1 | 15,05–15,08 | 5,73 / 0,15 | 101,473 / 118,614 / 119,731 ms | 18,557 / 108,165 / 108,165 ms | 6,31% de um core / 139.509.760 B | 0 drops, 0 overflow/starvation, 0 underruns em estado estável, stop limpo |
| Estático, ciclo 2 | 15,05 | 29,38 / 12,18 | 95,197 / 112,915 / 113,971 ms | 0 / 19,288 / 28,150 ms | 6,19% / 144.130.048 B | igual; stop limpo |
| Animado, ciclo 1 | 15,05 | 21,92 / 9,52 | 95,955 / 113,412 / 114,138 ms | 0 / 10,819 / 25,765 ms | 6,44% / 133.709.824 B | igual; stop limpo |
| Animado, ciclo 2 | 15,07 | 29,47 / 23,95 | 93,167 / 110,648 / 111,539 ms | 0 / 22,239 / 29,169 ms | 6,57% / 133.791.744 B | igual; stop limpo |

O estímulo animado era uma janela AppKit local a 30 FPS, não um vídeo de referência nem uma taxa de saída garantida. A taxa de frames completos oscilou entre ciclos; o melhor ciclo completou 23,95 FPS, mas o primeiro só 9,52 FPS. A tela recebeu 29,47 FPS no segundo ciclo. Portanto a taxa de captura disponível não é o gargalo único demonstrado e esta medição não estabelece um gate de 30 FPS. No teste estático, `frames_complete` representa mudanças visuais reconhecidas pelo ScreenCaptureKit, não frames de saída necessariamente apresentados; não trate essa taxa como FPS do stream em conteúdo imóvel. O skew calculado pelo timestamp da última mudança de conteúdo alcançou 55,6 s na janela estática mais esparsa e 11,3 s na primeira janela animada. Esse valor mede a idade da última mudança reconhecida, não atraso de transporte de uma imagem estática, e foi excluído de qualquer conclusão de sincronização. A captura→retirada por timestamp também inclui a semântica de frame/latest e não substitui uma medida óptica de captura→present.

Na mesma execução, latência p50 / p95 / p99 até a retirada pelo consumidor ficou em **12,248–12,320 / 12,840–12,901 / 12,976–13,141 ms** para o microfone e **12,145–12,166 / 12,701–12,746 / 12,783–12,863 ms** para o process tap. O relatório não mede latência de playout acústica nem a ida/volta de playback; esta última exige loopback físico e permanece coberta apenas por ensaio separado. As taxas de captura e playback negociaram 48 kHz; não houve conversões/resampling no período estável (`format_conversion_blocks=0`).

Em carga concorrente, p95 dos callbacks ficou em 3–12 µs para ScreenCaptureKit, 7–11 µs para microfone, 8–12 µs para process tap e 8–10 µs para AudioQueue; os máximos observados chegaram a 406 µs, 21 µs, 52 µs e 33 µs, respectivamente. As filas chegaram a 3/3 buffers de tela, 15/16 de microfone, até 3/8 do process tap e 7 buffers de playback; câmera chegou a 5/8 em uma janela estática. Nenhum drop, overflow, starvation ou underrun de playback ocorreu durante as janelas estáveis medidas. Playback teve até 12 underruns antes do corte inicial de 5 s em outras janelas; os ciclos desta tabela marcaram zero depois do warmup. Compute Metal da captura teve p95 entre 0,585 e 1,448 ms, sem backpressure. Não alteramos prioridades/workers: a duração medida dos callbacks não aponta essa fronteira como gargalo. CPU/memória e ausência de falhas mostram estabilidade neste ensaio, mas não provam melhora em relação ao teste anterior sem a mesma instrumentação/cenário.

Uma tentativa de reduzir a fila do ScreenCaptureKit de 3 para 1 não satisfez o critério de zero drops: ocorreram três drops de tela durante a integração concorrente. A capacidade padrão foi restaurada para 3. O registro da tentativa fica em [experimento rejeitado](evidence/macos/screen-share-system-audio/2026-12-04/screen-queue-capacity-1-rejected.json). Não foi medido consumo de energia de forma confiável. Também não foram medidos: acústica/latência de playout externa, espera de fila até o encoder no perfil concorrente, captura→present com instrumentação óptica, tráfego/cópias internas de CoreMedia/driver, uso por thread e energia/termal.

Evidências: [tela estática, dois ciclos](evidence/macos/screen-share-system-audio/2026-12-04/current-static-final-run-01.json), [janela animada, dois ciclos](evidence/macos/screen-share-system-audio/2026-12-04/current-motion-final-run-01.json), [baseline concorrente antes da instrumentação](evidence/macos/screen-share-system-audio/2026-12-04/current-baseline-concurrent-metal-run-01.json). Este trabalho adicionou telemetria e preservou as filas/agendamento sem mudanças sem ganho demonstrado. O checklist MVP macOS foi retomado e suas frentes standalone foram fechadas com os gates já aprovados; não foram feitas novas otimizações para fechar esses critérios. Os adapters e evidências Linux/Windows não foram alterados. **TODO de performance para Linux/Windows:** coletar baselines release equivalentes em hardware nativo e só então avaliar filas, callbacks, transfers e scheduling específicos desses adapters.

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
