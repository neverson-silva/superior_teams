# Decisões de Dependências — `native-media-effects`

| Capacidade | Crate Escolhido | Versão / Licença | Justificativa |
|---|---|---|---|
| **Áudio DSP (AEC3, NS, AGC2, HPF, VAD)** | `sonora` | `0.3.0` / `BSD-3-Clause` | Port puro em Rust do WebRTC APM. Inclui AEC3, Noise Suppression, AGC2, High-Pass Filter e SIMD (`sonora-simd`, `sonora-fft`). Zero dependência C++. |
| **Redimensionamento SIMD (CPU)** | `fast_image_resize` | `6.2.0` / `MIT OR Apache-2.0` | Redimensionamento rápido com SIMD (NEON, SSE4.1, AVX2) para máscaras, backgrounds e downscale de blur. |
| **Carregamento de imagens de fundo** | `image` | `0.25` (default-features = false, png/jpeg) / `MIT OR Apache-2.0` | Já presente no `superior_gpui` (`0.25.10`), usado para decodificar imagens de virtual background. |
| **Observabilidade** | `tracing` | `0.1` / `MIT` | Telemetria estruturada sem overhead quando desativado. |
| **GPU Compute / Composição (opcional)** | `wgpu` | `31.0.1` / `MIT OR Apache-2.0` | Mesma versão já usada em `media-platform` (Linux). Feature `gpu` opcional. |
| **Segmentação ONNX / bgmatte (opcional)** | `bgmatte` / `ort` | `0.1.0` / `2.0.0-rc.15` | Feature `bgmatte` / `ort` opcional para não forçar download de binários C++ do ONNX Runtime no build padrão offline. |
| **macOS Native Vision / Core ML / Metal** | `objc2`, `objc2-vision`, `objc2-core-video`, `objc2-foundation` | `0.6.5` / `0.3.2` | Mesmas versões já presentes no `Cargo.lock` de `native-media-engine`. |

## Dependências Descartadas no Build Padrão (MVP)
- `ort` como dependência obrigatória: `ort 2.0.0-rc.15` habilita `download-binaries` por padrão e baixa binários C++ durante o `cargo build`. Mantido apenas atrás da feature opt-in `ort` / `bgmatte`.
- `DeepFilterNet` duplicado: `native-media-engine/vendor/deep_filter` já existe no engine para macOS; `sonora` cobre AEC3 + NS + AGC2 + HPF em Rust puro nos 3 SOs sem duplicar pesos ONNX.
