# Decisões de Dependências — `native-media-effects`

| Capacidade | Crate Escolhido | Versão / Licença | Justificativa |
|---|---|---|---|
| **Áudio DSP (AEC3, NS, AGC2, HPF, VAD)** | `sonora` | `0.3.0` / `BSD-3-Clause` | Port puro em Rust do WebRTC APM. Inclui AEC3, Noise Suppression, AGC2, High-Pass Filter e SIMD (`sonora-simd`, `sonora-fft`). Zero dependência C++. |
| **Supressão neural de ruído** | `deep-filter-rt` | `0.2.0` / `MIT OR Apache-2.0` | DeepFilterNet3 em Rust puro, com modelo embarcado. MSRV 1.96; ativo para captura mono a 48 kHz; Sonora permanece como APM e fallback explícito. |
| **Redimensionamento SIMD (CPU)** | `fast_image_resize` | `6.2.0` / `MIT OR Apache-2.0` | Redimensionamento rápido com SIMD (NEON, SSE4.1, AVX2) para máscaras, backgrounds e downscale de blur. |
| **Carregamento de imagens de fundo** | `image` | `0.25` (default-features = false, png/jpeg) / `MIT OR Apache-2.0` | Já presente no `desktop` (`0.25.10`), usado para decodificar imagens de virtual background. |
| **Observabilidade** | `tracing` | `0.1` / `MIT` | Telemetria estruturada sem overhead quando desativado. |
| **GPU Compute / Composição (opcional)** | `wgpu` | `31.0.1` / `MIT OR Apache-2.0` | Mesma versão já usada em `media-platform` (Linux). Feature `gpu` opcional. |
| **Segmentação ONNX / bgmatte (opcional)** | `bgmatte` / `ort` | `0.1.0` / `2.0.0-rc.15` | Feature `bgmatte` / `ort` opcional para não forçar download de binários C++ do ONNX Runtime no build padrão offline. |
| **macOS Native Vision / Core ML / Metal** | `objc2`, `objc2-vision`, `objc2-core-video`, `objc2-foundation` | `0.6.5` / `0.3.2` | Mesmas versões já presentes no `Cargo.lock` de `native-media-engine`. |

## Dependências Descartadas no Build Padrão (MVP)
- `ort` como dependência obrigatória: `ort 2.0.0-rc.15` habilita `download-binaries` por padrão e baixa binários C++ durante o `cargo build`. Mantido apenas atrás da feature opt-in `ort` / `bgmatte`.

## Pipeline Neural de Áudio
- `deep-filter-rt` é uma dependência publicada resolvida pelo Cargo; nenhum crate local ou caminho de dependência aponta para `vendor/`.
- O modelo DeepFilterNet3 processa quadros mono de 480 amostras a 48 kHz. Outros formatos usam a supressão do Sonora APM.
- O adapter monitora o tempo por quadro e troca para a supressão do Sonora quando cinco quadros consecutivos excedem 10 ms. Falhas de inicialização, processamento e formato ficam disponíveis no status de degradação.
- O modelo é inicializado ao criar o pipeline, antes da abertura da captura da chamada. O tempo real e a qualidade precisam ser medidos no runtime da plataforma; compilação não comprova desempenho.
- O crate upstream documenta o runtime e os requisitos de formato em [`deep-filter-rt`](https://docs.rs/deep-filter-rt/0.2.0/deep_filter_rt/).
