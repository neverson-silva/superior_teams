# Teams background effects: reverse engineering notes

**Status:** static investigation, incomplete. No application code was changed and Teams was not launched.

**Scope:** the installed Microsoft Teams macOS build on this Mac and the corresponding effect path visible in the shipped JavaScript/native artifacts. This report distinguishes artifact facts, Microsoft-published research, and inference. It does not claim that the internal pipeline has been recovered in full.

## Finding

Teams' visual quality is not explained by a single blur kernel or by choosing a higher segmentation quality flag. The available evidence points to a multi-stage media pipeline:

1. The calling client queries which camera effects are supported and sends an effect mode through SlimCore.
2. SlimCore's media stack creates a video-effects processor and resolves the effect/model configuration.
3. A segmentation complexity ladder selects among model levels and can retrieve model assets from configured URLs.
4. SlimCV supplies video segmentation, beautifier segmentation, blur and replacement processor factories.
5. Background segmentation produces a matte; a separate mask processor refines it; background modification blurs or replaces the background using a video memory pool.
6. A video-effects transform returns frames to the source pipeline and tracks processing, color conversion, FPS and drops.

The exact current Mac model weights, selected ladder level, inference compute unit, mask/refinement parameters, and per-frame runtime ordering remain unknown. Therefore this is **not enough to reproduce the current Teams Mac effect identically**. It is enough to reject the current simple Vision-mask-plus-basic-blur implementation as an adequate architectural match and to inform the Tauri replacement design.

## Artifacts inspected

Installed application: `/Applications/Microsoft Teams.app`, bundle version `26304.1206.5384.1209`.

| Artifact | Observation | Evidence/identity |
|---|---|---|
| `Contents/Resources/client-bindings/calling_electron_bundle.js` | Static caller bridge for device effects, capability query, image selection and mode conversion. | SHA-256 `40c816fa520049feafcf591be0fad9c2395971aed68f59614a32ceafc001a9bc`; REA graph Evidence `ev_46f579394f2ae3888a9d091ece578dde87784a7bc8c6540ec971abd72c1504e8` (partial semantic coverage). |
| `Contents/Frameworks/libSlimCoreWebview2.dylib` | Depends on `libSlimCV.dylib`, `libRtmControl.dylib`, `libRtmMediaStack.dylib`, AVFoundation, VideoToolbox, CoreVideo, Metal, MetalKit and IOSurface. Strings expose effect-control and AI-model lifecycle entry points. | SHA-256 `409ad51be405f92bbc2c3c1bdf9c7cafd91764b473a1fe1271f248cf65a322c9`. |
| `Contents/Frameworks/libSlimCV.dylib` | Exports C++ factories for video/slim segmentation, beautifier segmentation, blur and replacement. Imports/links CoreML, CoreVideo, CoreImage, VideoToolbox and weak Metal. | SHA-256 `64661362cb0d70a850a4d3c8ad014311a8bf14720ea8f6ebb43cd3dfd29c8144`; REA inventory `ev_737218dbcaf00da4c6001d0d40dd3178b805d76e1dd8508c0190b1c471d86774`; matching strings `ev_96108b692d504c64d0c6fd37a6d4cacd67908ce0ae1d6ea9c4f4239c0e42a5bc`. |
| `Contents/Frameworks/libRtmMediaStack.dylib` | Contains the orchestration/processing vocabulary, ladder settings, model URL keys, metrics and embedded source-path strings for segmentation, mask processing and background modification. | SHA-256 `43d7ffe8bc101f1092b1ab1b3cc0c52cf147f95d966376bd3f96a4f8fbc6aee0`. |

The app bundle search found no packaged `.onnx`, `.tflite`, `.mlmodel`, or `.mlpackage` effect model. The Teams group container exists, but macOS denied access to it; I did not try to bypass that restriction. The Teams process was not running, so no live effect selection, model choice or runtime trace was observed.

## Reconstructed call and processing path

### Client-side effect selection

The shipped `calling_electron_bundle.js` contains these static operations:

- `getDeviceEffectsCapabilityAsync(device, effect)` awaits media readiness and calls `_slimcoreInstance.getDeviceEffectsCapability(...)`.
- `setDeviceEffectsAsync(device, mode)` awaits media readiness, converts the numeric mode, then calls `_slimcoreInstance.setDeviceEffects(...)`.
- `setBackgroundImageAsync(device, image)` awaits media readiness and calls `_slimcoreInstance.setBackgroundImage(...)`.
- It also forwards video-effect messages and can query a capture frame without effects.

The observed mode conversion is:

| Client value | SlimCore mode |
|---:|---|
| 0 | Off |
| 1 | BackgroundBlurDefault |
| 2 | BackgroundBlurLight |
| 4 / 8 | BackgroundBlurExperimental_1 / _2 |
| 16 | BackgroundReplacement |
| 32 / 64 / 128 | WhiteboardZoom / Cleanup / MotionDetection |
| 96 / 192 / 224 | Whiteboard combinations |

This proves a bridge contract and available mode names in this build. It does not prove which mode the Teams UI selects for a particular device or whether these modes share the same model.

### SlimCore and media-stack orchestration

Strings in SlimCore and RtmMediaStack show:

- `EngineSetDeviceEffects`, `EngineGetDeviceEffectsCapability`, `EngineSetBackgroundImage`, and `EngineSendMessageDeviceVideoEffects` entry points.
- A `DeviceEffectsExtension`, `VideoEffectsBinding`, `VideoEffectsJson` handler, starting-effect configuration, and effect event source/listener.
- `VideoEffectsProcessor`, `VideoEffectsPostProcessor`, `VideoEffectsTransform`, and `VideoEffectsTransform2` session types.
- A `VideoEffectsFactory` that receives a video memory pool and creates effect components; `BackgroundSegmentation` and `BackgroundModification` are separate components.
- `BackgroundModification` is constructed with the video memory pool and a background-segmentation object; its callback creates/uses a `SlimCV::SlimFilter::IReplacementProcessor` asynchronously.
- `libSlimCV` exposes factories named `CreateVideoSegmentation`, `CreateSlimSegmentation`, `CreateBeautifierSegmentation`, `CreateBlurProcessor` and `CreateReplacementProcessor`.

This places the effect inside the native video source pipeline. It is not a WebView canvas filter. On macOS it is linked to native CoreVideo/IOSurface/Metal/VideoToolbox APIs. That is consistent with a GPU-capable native path, but linking a framework or seeing GPU-related symbols does not prove every stage executes on the GPU.

### Model selection and adaptation

The media-stack artifact contains these configuration keys:

- `SegmentationComplexityLadderEnabled`, `ForcedSegmentationLadderLevel`, and `SegmentationComplexityLadderDownloadHighPriority`.
- `SegIdealProcessTimeMs` and `SegIdealProcessTimeOnBatteryMs`.
- `GuidedFilterMinLadderLevel`, `MappingModelInterval`, `WeatherPersonLumaCompressionFactor`.
- `SegmentationURL_Portrait`, `SegmentationURL_0` through `_4`, `PersonSegURL`, and `CleanupURL`.
- `EnableVideoEffectsInferenceEngineAsyncSetup`.

The strings establish that the shipped implementation can choose model/complexity levels, account for battery, use separate person/cleanup model URLs, and asynchronously set up an inference engine. They do not give the actual URL values, model files, ladder-to-model mapping, timing thresholds or current selected level. The model URLs appear to be runtime configuration rather than bundled model assets.

### Inference and mask processing

The binary includes a `CoreMLInferenceEngine` implementation and log messages for:

- Core ML model creation from in-memory model bytes (`CreateSession` accepts a byte span); external weights are reported unsupported by this engine.
- model load/compile/specialize failures and inference failures.
- `CoreML initialized: compute_unit=%s`, OS version/build, and environment hash.
- a minimum OS check of macOS 15.0 for this Core ML engine.

This is strong evidence that the current macOS build has a Core ML inference route. The compute-unit value is dynamic and was not recovered; the artifact alone does not tell us whether a given model runs on Apple Neural Engine, GPU, CPU, or a combination. A separate mask processor exists (`MaskProcessor.cpp` source path in embedded strings), along with a `BeautifierSegmentation` implementation and a “guided filter” ladder setting. Exact mask geometry, alpha calibration, edge thresholds, temporal smoothing and cleanup order are not recoverable from these strings.

### Blur, replacement and frame handoff

`BackgroundModification` is separate from `BackgroundSegmentation`. It consumes segmentation output, a native video memory pool and a replacement processor; effect modes include blur and image replacement. The media stack tracks a GPU-status field and transform statistics for input/output FPS, processing time, color-space-conversion time, effect duration and dropped frames.

The artifact therefore indicates explicit accounting for conversion and frame flow, plus GPU-aware processing. It does not expose kernel source, blur radius/sigma, number of passes, mask feathering, color-space math, pixel formats selected for each device, or whether every operation is zero-copy. “Uses Metal/IOSurface” should not be upgraded to a claim of end-to-end GPU residency without runtime tracing.

## Public Microsoft research that explains the quality gap

Microsoft's presentation [Person Segmentation in Teams](https://www.microsoft.com/en-us/research/wp-content/uploads/2026/05/mlads_2022_person-_segmentation_in_teams.pdf) describes the **Teams for Windows** design presented in 2022. It is useful architectural evidence, not proof that this 2026 macOS binary uses those exact models:

- Device-specific model scaling: 1x/2x/3x, with larger models used on faster devices when not on battery.
- Latency-constrained differentiable architecture search, measured against target-device latency rather than MAC/FLOP counts.
- A mapping model that updates scene information every 300 frames and a segmentation model that emits a mask every frame, exploiting temporal redundancy.
- Deep Guided Filtering: low-resolution CNN predicts linear color-classifier parameters; a lightweight full-resolution operation computes alpha from Y/U/V (`α = Y aY + U aU + V aV + b`).
- Published Windows figures for that research: around 95.3% IoU at 1x and 1.99 ms for one model result; the presentation reports about 6 ms/frame in 2022 telemetry including segmentation and blur/replacement. Those figures are historical and hardware-specific, not a target guarantee for this Mac.

This is a much stronger explanation for Teams' hair/hand boundaries than simply selecting “accurate” segmentation and applying a Gaussian blur. It combines model quality, temporal scene mapping, high-resolution guided matte reconstruction, adaptive complexity, and optimized native composition.

Microsoft's [Windows Studio Effects overview](https://learn.microsoft.com/en-us/windows/ai/studio-effects/) separately says Teams can use Windows Studio's NPU-accelerated background segmentation on supported Windows devices. That is a Windows-specific OS acceleration path; it cannot be assumed to be the macOS or Linux implementation.

### Candidate model constraints

The first model candidates already show why a name like “real-time matting” is not enough to choose:

- [Robust Video Matting](https://github.com/PeterL1n/RobustVideoMatting) has recurrent temporal state and publishes ONNX and fixed-shape Core ML variants, but the official repository is GPL-3.0. It is not a safe default for bundling into a differently licensed desktop app without an explicit distribution/license decision.
- [MODNet](https://github.com/ZHKKKe/MODNet) is Apache-2.0 and designed for real-time portrait matting. The official repository describes a single-image model; its ONNX guide points to a community export. A separate temporal mechanism would be needed to avoid frame-to-frame edge flicker, and the model still needs evaluation on hands, glasses, hair, low light, off-center subjects and backgrounds like the user's room.
- The published Teams mapping-model/Deep Guided Filtering work is an architectural reference, not a redistributable trained model or implementation package.

No candidate is selected in this investigation. Provider compatibility, tensor layout, model weight provenance/license, frame-to-frame quality, and actual end-to-end latency must be verified before choosing the Tauri runtime model.

## What prevents an identical reconstruction today

The following are still unobserved or unavailable:

1. The model artifacts and exact version selected by this Teams account/device. The app bundle does not contain them; its group container is blocked by macOS privacy controls in this session.
2. Runtime configuration values for `SegmentationURL_*`, the current ladder level, battery/thermal/device policy, and which inference engine was selected.
3. The exact input format/size, resize and normalization, output tensor interpretation, mask calibration and cleanup stages for the current Mac model.
4. Temporal mapping, smoothing/history and guided-filter coefficients used by the current Mac build.
5. Whether inference is ANE/GPU/CPU and which stages in `VideoEffectsTransform` run on GPU for this exact Mac.
6. Current effect mode picked by the Teams UI, event order, error fallback and actual source-frame timing. Teams was not running, so there is no controlled runtime trace.
7. The media-stack Ghidra search/decompilation did not complete within the provider response window. Relevant symbols/strings were recorded from the shipped bytes, but internal functions were not recovered from this 37 MB stripped binary.

There is no supported public SlimCore/SlimCV SDK or header set in the inspected bundle. `libSlimCV` exports C++ ABI factories, but the contracts depend on SlimCV interface/vtable types and result/options layouts; those declarations were not found. Linking Tauri to a private library copied from Teams would bind the app to Microsoft's installed Teams version and private C++ ABI, and the model delivery/configuration path would still be absent. So direct calls into Teams' private dylibs are not yet a viable or stable integration contract, even though some factory symbols are exported.

## Consequence for SuperiorTeams

The authorized fallback applies: we do **not** have enough evidence for an identical binary/API-level clone. Continue toward a Tauri-owned effect service that connects to the Native Media Engine's camera/video frames, but keeps segmentation/composition outside `native-media-engine` as requested.

The Microsoft research suggests what the replacement should preserve conceptually:

1. Accelerator-first inference with a CPU fallback and an explicit report of the provider actually used.
2. Device/battery-aware quality levels, selected at session start and adjusted with measured latency.
3. Recurrent/temporal scene mapping separated from per-frame mask inference.
4. High-resolution matte refinement (guided filtering or equivalent), temporal edge stability, and explicit hand/hair tests.
5. GPU composition/blur/replacement after mask inference, with bounded frame queues and no unmeasured CPU readback.
6. Separate measurements for inference, mask post-processing, color conversion, GPU composition and total capture-to-encoder latency.

ONNX Runtime is a practical cross-platform inference host, not a magic “100% GPU” guarantee. Mac can use Core ML; Windows can use WinML/DirectML or Windows Studio Effects where available; Linux needs runtime capability detection and a suitable provider for the installed GPU. The model must be tested per provider, and CPU-partition fallback must be visible rather than silent.

## Current repository mismatch

The current repo architecture document still describes Vision/Metal effects in the macOS Native Media Engine adapter. That is the current implementation, but it conflicts with the requested destination: effect inference and composition should live in the Tauri application's backend, while the Native Media Engine supplies camera capture/native video I/O/encoder surfaces. This report makes no code change; the eventual migration should move effect ownership across that boundary deliberately and keep Linux/Windows adapters untouched until their separate work is authorized.
