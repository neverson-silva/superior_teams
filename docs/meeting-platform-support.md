# Meeting platform support

The meeting window and native calling engine target macOS, Windows, and Linux. The Rust calling engine is a local source dependency in this workspace; keep it in source distributions and CI builds. A successful native build does not prove that a particular machine exposes a camera, microphone, screen-capture portal, or hardware encoder.

| Platform | Video encode path | Screen capture | Runtime requirements |
| --- | --- | --- | --- |
| macOS | VideoToolbox is preferred when available; WebRTC software encoding is the fallback. | The macOS system screen-capture picker. | Grant camera, microphone, and screen-recording access when macOS asks. |
| Windows | Media Foundation H.264 hardware MFTs are preferred. The encoder uses D3D11 NV12 surfaces and falls back to OpenH264 when a driver does not expose a usable hardware transform. | Native desktop/window capture. | Grant camera and microphone access in Windows privacy settings. Use the MSVC target and the matching static CRT configuration. |
| Linux on X11 | VAAPI or NVENC is preferred when the build includes the backend and the installed driver supports the requested format; WebRTC software encoding is the fallback. | X11 desktop/window capture. | Install the Tauri WebKitGTK runtime dependencies and X11 capture libraries. |
| Linux on Wayland | VAAPI or NVENC is preferred under the same driver/build conditions; software encoding is the fallback. | The XDG ScreenCast portal and its PipeWire stream. The app opens the compositor's picker and uses the selected stream. | The desktop must provide a working ScreenCast portal and PipeWire session. `WAYLAND_DISPLAY` is preferred for session detection; `XDG_SESSION_TYPE=wayland` is also recognized. |

## Hardware preference and fallback

Encoder discovery happens in the native WebRTC factory. It puts available platform hardware encoders ahead of software formats for negotiation. Windows enumerates synchronous and asynchronous hardware H.264 Media Foundation transforms, binds a D3D11 device manager, and submits NV12 DXGI surfaces. A small surface pool bounds GPU allocations while frames are in flight. OpenH264 remains the automatic fallback if D3D11, the driver MFT, the selected resolution, or encoding itself fails.

macOS VideoToolbox and Linux VAAPI/NVENC remain capability-based. A machine with no compatible GPU, driver, codec profile, or hardware MFT will use the software fallback; software is a resilience path, not the preferred path. The Media Foundation implementation has been syntax-checked with the available Windows cross-compiler, but still requires a Windows build/link and runtime validation on Intel, AMD, and NVIDIA hardware before claiming device-level coverage.

Background segmentation is a separate pipeline from video encoding. It now prefers DirectML on Windows, Core ML on Apple Silicon, and WebGPU on Linux x86_64 when the corresponding ONNX Runtime execution provider is available. Linux bundles include the ONNX Runtime shared providers and Dawn libraries in the Tauri resource directory, and the executable has a matching relative runtime search path. If the provider cannot create or sustain a session, the ladder falls back to the CPU model. The Linux WebGPU path requires a working Vulkan-capable WebGPU adapter; other Linux architectures continue with CPU segmentation while retaining platform video encoder acceleration where available.

## Wayland and PipeWire

Wayland screen capture is compositor-controlled. The app cannot replace a missing portal or PipeWire service with direct capture without bypassing the desktop security boundary. If the portal/stream cannot be created, screen sharing reports the localized portal-unavailable notice; the meeting, camera, and microphone remain available. X11 continues to use native source enumeration and does not require PipeWire.

Camera, microphone, screen sharing, AI background effects, and hardware encoder behavior still require runtime validation on each OS and desktop environment. The Windows Media Foundation encoder was syntax-checked with the available cross-compiler but not linked or exercised on Windows hardware. In particular, X11 and Wayland must be validated separately, and Wayland screen sharing must be checked with both a working portal/PipeWire session and an unavailable service to confirm the graceful error path. On Linux architectures other than x86_64, AI background segmentation remains CPU-only because this build does not package a GPU execution provider for those targets.
