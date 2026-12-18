# `media-engine-lab`

Host standalone para inspecionar a engine e executar os fluxos locais que já existem. Usa a API por Application Services do crate `media-engine`; permanece fora do app Tauri e não usa WebView para capturar ou processar mídia.

Exceções diretas ao adapter devem se restringir à fronteira nativa do host — como criar a janela/surface, dirigir picker no event loop, medir adapter em benchmark ou inspecionar métricas e recursos específicos do SDK — e devem continuar documentadas em `docs/media-engine/ARCHITECTURE.md`.

Consulte a [matriz de testes e execução](../../../docs/media-engine/TEST_MATRIX.md) antes de iniciar fluxos com câmera, áudio, tela, permissões ou hardware.

## Linux KDE + PipeWire

Para compilar no Fedora, use Rust/Cargo 1.87 ou posterior, compilador C++, `pkgconf-pkg-config`, `wayland-devel`, `pipewire-devel`, `pipewire-jack-audio-connection-kit-devel` e `alsa-lib-devel`. O caminho GPU em runtime também precisa de `vulkan-loader` e de um driver Vulkan funcional. Instale com:

```sh
sudo dnf install rust cargo gcc-c++ make pkgconf-pkg-config wayland-devel pipewire-devel pipewire-jack-audio-connection-kit-devel alsa-lib-devel vulkan-loader
```

No Fedora KDE/Wayland exercitado, Rust/Cargo 1.100.0 e essas dependências estão instalados. `cargo build --workspace --all-targets --release --locked` passa no host atual; a suíte completa, Clippy estrito e formatação também passaram em [run-48](../../../docs/media-engine/evidence/linux/kde_wayland_pipewire/2026-12-05/run-48.json). Com uma câmera acessível:

```sh
cargo run --locked -p superiorteams-media-engine-lab -- camera-roundtrip --require-vulkan --frames 30 --seconds 15
cargo run --locked -p superiorteams-media-engine-lab -- camera-roundtrip --cpu-only --frames 30 --seconds 15
cargo run --release --locked -p superiorteams-media-engine-lab -- camera-benchmark --warmup-seconds 3 --seconds 30 --require-vulkan --output /tmp/native-media-engine-linux-camera-benchmark.json
cargo run --locked -p superiorteams-media-engine-lab -- camera-preview --seconds 10
cargo run --locked -p superiorteams-media-engine-lab -- camera-preview --window-validation
cargo run --locked -p superiorteams-media-engine-lab -- screen-capture --seconds 5
cargo run --locked -p superiorteams-media-engine-lab -- screen-capture --window-only --seconds 5
cargo run --locked -p superiorteams-media-engine-lab -- screen-capture --system-audio --device SINK --seconds 5
```

`camera-roundtrip` prefere Vulkan compute YUYV→NV12 e codifica/decodifica H.264. Com `PreferHardware`, o adapter tenta abrir sessões H.264 reais por FFmpeg/NVENC ou VA-API no encode e NVDEC ou VA-API no decode; quando o driver, o codec ou o build FFmpeg não oferece a sessão, seleciona OpenH264 e imprime o motivo. `RequireHardware` falha com o diagnóstico da sonda. `--require-vulkan` transforma indisponibilidade/falha do compute em erro e `--cpu-only` pula import/processamento Vulkan. Vulkan compute não é Vulkan Video: o encode/decode Vulkan exige queues e perfis Vulkan Video. Upload de NV12 no processo FFmpeg e readback de decode são cópias medidas, não zero-copy. A API `VideoService::compose` compõe de uma a nove fontes NV12 por Vulkan, com aspect-fit, skew limitado a 50 ms, domínio de clock comum obrigatório e métricas de cópia/upload/readback. `screen-capture --system-audio` calcula skew/jitter só para pares com clock comum; PTS de stream contra graph clock é mostrado como não verificado. `camera-preview` abre uma janela Wayland, converte NV12 em shader Vulkan e apresenta na surface; reporta row-pack, upload, readback e upload de textura. `screen-capture` abre o Portal KDE para seleção e consentimento; use `--window-only` para restringir o seletor a janelas ou confirme `Portal selected source` no resultado normal. A captura simultânea de áudio abre o seletor de tela e monitor do sink. `SINK` aceita o ID ou nome do monitor PipeWire de uma saída.

`camera-preview --window-validation` executa uma sequência curta de pedidos de resize, fullscreen e minimização, seguida de um resize final. O modo dura ao menos 8 segundos e reporta os eventos de resize, escala e oclusão que o compositor realmente envia; pedidos de fullscreen/minimização não equivalem a confirmação do estado.

No Wayland, `winit` confirma fullscreen pelo estado de `configure`, mas não expõe o estado minimizado e ignora a solicitação de desminimizar. O harness registra esses limites e não conta o pedido como restauração. O teste `pipewire_sink_monitor_soak_releases_buffers_and_cleans_up_resources` faz um soak passivo do monitor de saída sem gerar som; consulte `wpctl status` e substitua `57` pelo ID atual do sink antes de executá-lo por 15 minutos: `SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK=57 cargo test --locked --offline --test linux_pipewire_audio_capture pipewire_sink_monitor_soak_releases_buffers_and_cleans_up_resources -- --ignored --exact --nocapture`. `SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SOAK_SECONDS` reduz a duração quando necessário.

O teste opt-in `portal_monitor_and_sink_monitor_soak_stays_bounded_and_reports_common_clock_sync` captura o monitor escolhido no Portal junto ao monitor de áudio do sink PipeWire, drena os streams e mede skew quando há timestamps no mesmo domínio. Selecione o monitor desejado no Portal KDE. Consulte `wpctl status` para obter o ID atual do sink; esses IDs mudam entre sessões. Exemplo desta execução: `SUPERIORTEAMS_PIPEWIRE_SYSTEM_AUDIO_SINK=70 SUPERIORTEAMS_SCREEN_AUDIO_SOAK_SECONDS=30 cargo test --locked --offline --test linux_portal_screen_capture portal_monitor_and_sink_monitor_soak_stays_bounded_and_reports_common_clock_sync -- --ignored --exact --nocapture`; troque `70` pelo ID atual. O teste exige sinal não silencioso no endpoint selecionado, não grava mídia em arquivos e valida limites de buffers/cleanup. Uma execução atual está em `docs/media-engine/evidence/linux/kde_wayland_pipewire/2026-12-13/run-118.json`.

No Linux, `camera-benchmark` usa a câmera física e faz warmup antes da janela medida. A rota `PreferHardware` é reportada com o codec efetivo e a causa do fallback; `--require-vulkan` falha se Vulkan não iniciar ou falhar durante o compute. Por padrão, o benchmark mantém a rota Vulkan com frame mapeado, row-pack e upload para permitir comparação histórica. Com `--prefer-dma-buf`, tenta a importação nativa e registra frames diretos, recusas, adapter, bytes lidos pelo shader, readback e p50/p95 do compute direto; cada recusa segue pelo fallback medido disponível. O JSON também registra FPS, intervalos PTS, CPU/RSS, drops, codecs, filas e bytes por estágio. As medições são evidência do host; elas não definem automaticamente metas de performance.
