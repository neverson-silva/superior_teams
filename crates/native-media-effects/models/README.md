# Bundled Person Segmentation Models

Both models are embedded offline. Tract executes the CPU graph. Linux WGPU and OpenVINO NPU use the square variant. Automatic blur keeps that variant stable across frames. Explicit CPU quality profiles can select landscape. Preprocessing stretches the full RGB frame to the exact tensor size and scales the complete mask back to the frame; this matches MediaPipe's `keep_aspect_ratio=false` graph. Both ONNX graphs already include sigmoid, so the output is a person probability in `0..1` and no second activation is applied.

| File | Input | Profile | SHA-256 |
| --- | --- | --- | --- |
| `selfie_segmenter_square.onnx` | `1 x 3 x 256 x 256` (RGB `0..1`) | `High` / `Ultra` / `Auto` | `3241ac4ad8aa35bdaf33946776db29f7c283a413aa0b0dacb9483594b4531aad` |
| `selfie_segmenter_landscape.onnx` | `1 x 3 x 144 x 256` (RGB `0..1`) | `Low` / `Medium` | `7a0adcfdb1715d3b0ff0f61486d8a181c33f4a208343a5abfccbc6540e872d24` |

## Model Details

Both models use Google's MobileNetV3-like Selfie Segmenter with custom decoder blocks. The square variant takes `[1,3,256,256]` and the landscape variant takes `[1,3,144,256]`, both RGB `float32` in `0..1`; each returns one person-probability plane at its input resolution. Google's model card says the model targets prominent people in interactive applications including video conferencing; it warns about degraded masks under low light, noise, fast motion, and large occluders, and occasional missing fingers. Most training examples came from front/back smartphone cameras in an AR application. The model card does not identify the complete proprietary training set. Evaluation reports average person IoU of about 96% on its own smartphone-image distribution; that number does not establish performance on this webcam sequence or other pose/lighting conditions.

The official MediaPipe CPU graph configures `ImageToTensorCalculator` with `keep_aspect_ratio: false` for both model shapes and `TensorsToSegmentationCalculator` with activation `NONE`. This repository uses the converted ONNX graphs, whose final node is already sigmoid. The runtime validates the output range and converts that probability directly to 8-bit mask values.

## PP-MattingV2 no pipeline Linux

PP-MattingV2 is integrated as a Linux x86_64 CUDA implementation of the same
`PersonSegmentationPort`. It feeds the shared `VideoPipelineOrchestrator`, so
both background blur and virtual background replacement use its mask. The
compositor stays independently selected. The adapter uses a 384×224 RGB
float32 NCHW input normalized to `[-1, 1]`, reads the model's single alpha
output, and marks it as an alpha matte. It does not apply another sigmoid or
temporal averaging to that output.

The PP-MattingV2 weights and CUDA-enabled ONNX Runtime are external assets, not
embedded in this repository. Configure `SUPERIOR_PP_MATTING_MODEL` and
`ORT_DYLIB_PATH` before creating the video pipeline. The adapter requests the
CUDA Execution Provider with CPU operator fallback disabled. If initialization
or inference fails under adaptive selection, the same frame is retried by the
next available segmenter.

## Alternativas avaliadas

PP-MattingV2 is already integrated as an optional Linux CUDA backend. The
remaining models are alternatives, not active adapters. Published throughput
figures below come from different hardware and runtimes and are not comparable
to this Rust/Linux pipeline.

| Model | Output and likely fit | Temporal behavior and deployment cost | License and decision |
| --- | --- | --- | --- |
| MediaPipe Selfie Segmenter (existing fallback) | Person probability at 256×256 or 256×144; designed for prominent people and interactive use. Fastest and smallest path in this crate. | Stateless per frame. The existing ONNX graph is integrated with Tract and the Linux WGPU plan. Fine hair and fingers remain model limitations. | Apache-2.0. Used by CPU/WGPU/NPU paths when selected. |
| MODNet | Trimap-free portrait alpha from one RGB frame; its detail branch is a better fit for hair and soft edges than a binary person mask. | Stateless, so it needs timestamp matching and can still flicker. The official repository points to community ONNX conversions rather than an official ONNX export. PaddleSeg lists a 6.5M-parameter MobileNetV2 variant; expect materially more compute than the current model. | Official code and model repository are Apache-2.0. A candidate for quality testing after ONNX conversion and parity checks. |
| PP-MattingV2 (integrated Linux CUDA backend) | Trimap-free human alpha; the adapter consumes a one-channel alpha output. | Stateless per frame. Alpha masks bypass temporal reuse and smoothing in the shared pipeline. Requires external ONNX and CUDA runtime assets. | PaddleSeg code is Apache-2.0. The upstream repository has an open question about license coverage of pretrained weights; the model is not bundled. |
| Robust Video Matting (RVM) | Predicts foreground and soft alpha; built specifically for human video matting and temporal coherence. | Four recurrent state tensors must stay associated with frame order and resolution. Official ONNX exports exist, but this crate's custom WGPU executor does not support the model yet. The project publishes GPU timings for older desktop cards; they do not predict MX450/NPU performance. | GPL-3.0. It has both substantial integration cost and a license incompatible with adopting it without a separate legal decision. |

Referências: [repositório do MODNet](https://github.com/ZHKKKe/MODNet), [catálogo de matting do PaddleSeg](https://github.com/PaddlePaddle/PaddleSeg/blob/release/2.10/Matting/README.md), [questão sobre a licença dos pesos PP-MattingV2](https://github.com/PaddlePaddle/PaddleSeg/issues/3955) e [repositório do RVM](https://github.com/PeterL1n/RobustVideoMatting).

## Origin and License

Google **MediaPipe Selfie Segmenter** (Tingbo Hou, Siargey Pisarchyk, Karthik Raveendran), licensed under the **Apache License, Version 2.0**.
ONNX conversions sourced from the ONNX Community (`onnx-community/mediapipe_selfie_segmentation` and `onnx-community/mediapipe_selfie_segmentation_landscape`), also under Apache-2.0.
The original [Google model card](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20MediaPipe%20Selfie%20Segmentation.pdf) and [official MediaPipe CPU graph](https://github.com/google-ai-edge/mediapipe/blob/master/mediapipe/modules/selfie_segmentation/selfie_segmentation_cpu.pbtxt) are the references for the model semantics and input geometry.
