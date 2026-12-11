# Bundled Person Segmentation Models

Both models are compiled into `native-media-effects` via `include_bytes!`, so inference runs offline in pure Rust (`tract-onnx`) with identical weights across macOS, Windows, and Linux and zero external C++ runtime downloads.

| File | Input | Profile | SHA-256 |
| --- | --- | --- | --- |
| `selfie_segmenter_square.onnx` | `1 x 3 x 256 x 256` (RGB `0..1`) | `High` / `Ultra` / `Auto` | `3241ac4ad8aa35bdaf33946776db29f7c283a413aa0b0dacb9483594b4531aad` |
| `selfie_segmenter_landscape.onnx` | `1 x 3 x 144 x 256` (RGB `0..1`) | `Low` / `Medium` | `7a0adcfdb1715d3b0ff0f61486d8a181c33f4a208343a5abfccbc6540e872d24` |

## Origin and License

Google **MediaPipe Selfie Segmenter** (Tingbo Hou, Siargey Pisarchyk, Karthik Raveendran), licensed under the **Apache License, Version 2.0**.
ONNX conversions sourced from the ONNX Community (`onnx-community/mediapipe_selfie_segmentation` and `onnx-community/mediapipe_selfie_segmentation_landscape`), also under Apache-2.0.
