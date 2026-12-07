# SuperiorTeams Video Effects — AGENTS.md

## 1. Purpose and ownership

`superiorteams-video-effects` is a standalone Rust library for realtime person segmentation, temporally stable matte refinement, background blur/replacement, and delivery of the processed video frame. It is a product capability that can be consumed by Tauri or another host; it is not a Tauri module and is not part of the Native Media Engine.

The crate owns effect-specific policy and processing orchestration. The host owns product UI, user preferences, meeting/prejoin lifecycle, and transport. The Native Media Engine owns device enumeration, permissions, capture, native frame/surface acquisition, and media I/O. Keep these responsibilities separate.

## 2. Non-negotiable principles

- **Standalone:** normal dependencies must not include Tauri, React, WebView, signaling, RTC, Graph, or product-specific meeting code. Consumers call a Rust API.
- **Hexagonal first:** platform-neutral domain/application code depends on ports; adapters implement ports. Platform SDKs and unsafe FFI stay inside the owning adapter. Dependency direction is inward only.
- **Multiplatform:** shared contracts and policies compile on macOS, Linux, and Windows. Implement and validate macOS first in this phase. Linux and Windows are explicit future targets; do not add native implementations, SDK dependencies, speculative stubs that claim support, or change their existing Native Media Engine adapters without a separate task.
- **Zero-copy by contract:** preserve/import native frame storage and share compatible GPU surfaces between capture, inference preprocessing, composition, preview, and encoder. Never read pixels back to CPU or round-trip a frame through CPU memory on the accelerated path. GPU transforms or new GPU surfaces are acceptable when required by format/model constraints. A backend that forces a CPU round-trip must be reported as an explicit fallback and cannot be described as zero-copy. Prove every zero-copy claim with instrumentation and ownership tests.
- **Capability-driven:** choose runtime, model, and compositor based on probed device/runtime capabilities and measured compatibility. Do not infer acceleration merely because an API or GPU exists.
- **Reverse-engineering-led:** before selecting or replacing algorithms, inspect the installed reference application, public/private interfaces reachable through authorized tooling, runtime behavior, logs, model/config artifacts, and controlled visual scenarios. Record observations, confidence, provenance, and unknowns. Do not claim equivalence when evidence is incomplete. Never bypass OS permissions, protected storage, or access controls.
- **Evidence before optimization:** profile capture-to-output, inference, temporal refinement, composition, queueing, copies, memory, and power. Optimize the measured bottleneck.
- **Complete slices:** do not skip roadmap gates. A feature is complete only when its implementation, tests, diagnostics, and required manual evidence are recorded.

## 3. Standalone boundary and use of Native Media Engine

The production dependency graph of this crate must not depend on `superiorteams-media-engine`. The effects API accepts a host-provided frame/surface lease and returns an owned/leased processed surface under a documented lifetime and synchronization contract. It does not enumerate or open cameras itself.

Tests that need real camera, display, GPU, audio, or device capabilities must use `superiorteams-media-engine` through a **dev-dependency or external integration harness only**. Do not use raw platform APIs in effects tests to bypass the engine. Pure unit tests use synthetic fixtures and fakes; hardware tests are opt-in, separately named, and must not request permissions as a side effect of ordinary test runs.

The Native Media Engine may need a narrow interoperability contract for native surfaces, synchronization, and ownership. Such a contract must be generic media I/O, not segmentation/background-effect policy. Propose and document it before changing the engine. Do not copy frames through JSON/Base64 or an IPC serialization boundary.

## 4. Hexagonal dependency structure

```text
Host (Tauri or another consumer)
              │ public Rust API
              ▼
       video-effects facade
              │
     application services ───────► domain policies/types
              │                           ▲
              ▼                           │
        ports (contracts) ◄──────── adapters (injected)
                                  ├─ macOS (active implementation)
                                  ├─ Linux (future; TODO only)
                                  └─ Windows (future; TODO only)
```

- `domain`: effect modes/configuration, frame metadata, capability/result types, quality/latency policies, errors. No OS SDK, GPU API, runtime, file access, or product UI.
- `application`: cohesive use cases for session creation, processing, reconfiguration, diagnostics, and stop. Coordinates ports; no platform branching beyond composition-root selection.
- `ports`: minimal contracts for frame import/export/lease, segmentation inference, temporal state, GPU composition, capability probing, model asset resolution, clocks, and diagnostics. Keep frame ownership and GPU synchronization explicit.
- `adapters/macos`: macOS-only bindings for CoreML/selected inference runtime, Metal, CoreVideo/IOSurface interop, and native synchronization. This is the only implemented platform adapter during the current phase.
- `adapters/linux`, `adapters/windows`: documented TODO boundaries only until specifically authorized. No fake “working” adapters.
- `lib.rs`: public facade/composition API; do not leak private adapter types.

Do not create more crates, plugin systems, generic graph frameworks, or abstraction layers without a concrete build/runtime/ownership need. Keep one crate until evidence demonstrates independent versioning or native dependency isolation is needed.

## 5. Processing pipeline and performance contract

The intended logical pipeline is:

1. Import a native frame/surface with timestamp, color metadata, dimensions, layout, and synchronization/ownership token.
2. Select a negotiated path at session start: source format, model input, resolution/FPS, inference provider, compositor, output format, and pool capacity.
3. Run segmentation inference. Preserve temporal state per session; never share mutable recurrent state between cameras/sessions.
4. Refine/temporally stabilize the matte and edges at a quality level justified by measurement.
5. Composite original person pixels over original/blurred/replacement background on GPU.
6. Return the native output surface and timestamp to the host/encoder without CPU readback.

The frame path must not perform filesystem access, model discovery, provider selection, pool construction, unbounded allocation, blocking waits, or unbounded queueing. Prepare sessions and pools during open/reconfigure. Queues must be bounded and favor fresh video frames when overloaded. Preserve color/HDR metadata or perform an explicit, tested conversion.

Zero-copy means no CPU pixel copy/readback/round-trip across the accelerated path; it does not mean no GPU operation or no allocation ever. Any required GPU resize/normalization or output allocation is counted and documented. If a CPU fallback copies pixels, diagnostics must expose it, the reason, and the affected stages. Do not silently call a mixed CPU/GPU provider path “GPU-first.”

## 6. Reverse-engineering workflow

For each reverse-engineering task:

1. State the question and what observable outcome would answer it.
2. Inspect shipped artifacts and runtime behavior with authorized tools; capture tool/version/build identifiers.
3. Use controlled scenarios and one-variable-at-a-time observations. A user may offer a live Teams meeting for observation; request it only when runtime evidence is required and arrange a concrete, privacy-conscious capture plan first.
4. Separate direct observations, inferred behavior, and hypotheses. Include confidence and reproducibility.
5. Do not collect/store camera or meeting content unless the user explicitly authorizes that evidence. Prefer local metrics, synthetic frames, and ephemeral processing.
6. Compare the reference and candidate under the same camera, resolution, lighting, motion, background, and effect settings. Report quality and performance separately.
7. Update `docs/reverse-engineering.md` or a focused artifact and link findings to roadmap items before implementing a behavior whose design depends on them.

Reverse engineering informs our implementation; it does not authorize copying proprietary binaries/models or bypassing permissions. Prefer documented APIs, independently implemented algorithms, and models with verified licenses. Record model provenance, checksums, license, and redistribution constraints.

## 7. Platform policy

### macOS — current implementation target

Prioritize native CVPixelBuffer/IOSurface ingress and egress, Metal composition/refinement, and an inference path measured against CoreML and ONNX Runtime CoreML EP (or another justified runtime). Do not assume CoreML uses ANE, that all graph operators stay accelerated, or that sharing a CVPixelBuffer with a runtime is zero-copy. Prove provider partitioning and surface ownership on the actual host.

### Linux — future implementation

Keep shared APIs ready for capability negotiation, but leave all Linux native effect adapters as TODO in this phase. Future work must detect session/compositor/driver/runtime capabilities rather than presume a single Linux environment. Preserve the Native Media Engine's existing Linux adapters and evidence.

### Windows — future implementation

Keep shared APIs ready for capability negotiation, but leave all Windows native effect adapters as TODO in this phase. Future work must evaluate current Windows ML/ONNX Runtime options and D3D surface interop on actual supported systems. Preserve the Native Media Engine's existing Windows adapters and evidence.

Use target-specific dependencies and adapter-local platform gates. Shared domain/application code must compile on every target without loading an OS-only library. A future OS-only implementation must not change another OS adapter except for a genuinely neutral contract change with tests and documented justification.

## 8. Testing and quality gates

- Unit tests cover pure domain rules, configuration negotiation, queue policies, state transitions, matte metadata, timestamps, color handling, and errors using deterministic fixtures/fakes.
- Integration tests exercise the public API and real adapter. Use Native Media Engine as the sole source of PC hardware/device access in tests.
- macOS hardware tests are explicit opt-in and name the required device/permission. Keep synthetic and mock tests runnable without camera, microphone, screen-recording permission, or a GUI session.
- Add tests as features are implemented; the roadmap may not be marked complete based only on compilation. Every implemented behavior has tests appropriate to normal, boundary, failure, reconfigure, stop, and reopen paths.
- Test ownership and synchronization, pool exhaustion, stale frame dropping, session isolation, provider fallback visibility, no CPU readback on accelerated routes, and safe cleanup after partial initialization.
- Linux/Windows code is not to be implemented in this phase. Shared contract tests may run on those targets; they do not count as native adapter validation.
- Do not add/run tests or benchmarks unless the task authorizes them. When authorized, report exact commands, target, hardware, permissions, and results. Never call a cross-compile or fake an execution “100% tested.”

## 9. Definition of done

A roadmap item is complete only when all its checkboxes are supported by reviewable evidence: implementation in the correct layer, API/ownership documentation, relevant tests passing on the named target, diagnostics showing the effective path/fallbacks, and manual reference comparison where called for. Keep unvalidated platform work TODO. Update the roadmap and evidence artifact in the same change as the implementation. Do not skip, bulk-check, or infer completion from adjacent items.
