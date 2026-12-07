# Meeting pre-join reverse engineering

## Evidence

The Microsoft Teams macOS application was inspected with REA and Ghidra 12.2 using a thin arm64 copy of the installed Mach-O. The inspected binary SHA-256 was `8b533bee873352a22aceee2874849b1903b265f5edb9bbf645be50e7a9665006`.

Ghidra procedure searches found `osutils::openCameraSettings` at `0x100add288`, the `OpenCameraSettings` script-message processor at `0x100aea244`, and `msft::teams::native_modules::OsUtilsImpl::OpenCameraSettings` at `0x100afddec`. String/procedure inventory also exposed camera-on, green-screen and autoframing settings. This confirms a native media/device bridge and camera-effect controls. It does not prove which controls are shown in every Teams build or their runtime state.

The decompiled native layer does not contain the React/WebView DOM or its computed styles. Ghidra therefore cannot establish exact CSS values, dropdown geometry, animation timing, or all UI states. The supplied screenshot is the visual evidence for the shown pre-join layout; exact computed-style and live interaction evidence remains unavailable in this inspection. No undocumented UI behavior has been inferred from the native symbols.

### Focused Ghidra findings (2026-11-28)

- The universal executable had to be thinned to arm64 before Ghidra could import it. The analyzed slice is identified by the digest above; no Hopper analysis was used.
- `OsUtilsImpl::OpenCameraSettings` (`0x100afddec`) decompiles to a runtime error with the message `Not implemented!`. The bridge message processor and exported method exist, but this build does not implement the native action. The UI must not present a working “open camera settings” control based on that symbol alone.
- Ghidra's procedure inventory exposes the native `CustomVideoBackgroundModule` image-management surface, including `AddUserImageV2` (`0x1008e90f4`), `GetUserImagesV2` (`0x1008e9ebc`), `GetFullUserImagesV2` (`0x1008ea78c`) and `PersistGeneratedUserImages` (`0x1008ec5ec`), alongside image download/deletion routines. This supports a real user-image catalog and persistence path; it does not reveal the pre-join DOM or prove that every original Teams effect is available through this app's calling engine.
- A focused procedure/string check of the inspected trusted-UI bundles did not recover a pre-join page or style source. The checked bundle names and results are a bounded search, not proof that no other runtime-delivered UI exists.
- The current app's participant strip is populated from a temporary meeting-signaling roster snapshot (`get_meeting_prejoin_participants`), not the calendar invite list. The call engine filters the local participant and lobby entries before returning that snapshot. The React strip is omitted when the snapshot is empty; cached photos are optional and do not delay the names or preview.

The installed app also contains `Contents/Resources/client-bindings/calling_electron_bundle.js` (SHA-256 `4f354aa259ac27d2528c8f8b0ed00d09753a2503795bc5eb4bdb01097b288a03`). REA's inert JavaScript analysis and static string inspection found calling/device plumbing such as `getSystemDefaultDevices`, `getDefaultAudioDevices`, `getCameraList`, `getMicrophoneList`, `getSpeakerList`, `startAudio`, `startVideo`, `setMute`, and `setCamera`. The file is a calling bridge bundle, not the pre-join page's React/DOM source. Analysis did not execute the bundle; static names alone do not establish which code path the current Teams session uses. REA evidence: `ev_f9a0bb06f7f2d81ba9ec8fb348ca7fcef354ae17a8117fce1236e757dd3c7314`.

### Focused background-effect findings (2026-12-06)

- REA inspected the installed `/Applications/Microsoft Teams.app` and its `client-bindings/calling_electron_bundle.js`. Static JavaScript contains a SlimCore bridge for `setDeviceEffectsAsync`, `getDeviceEffectsCapabilityAsync`, and `setBackgroundImageAsync`, and maps distinct native effect modes including default/light blur, experimental blur and replacement. REA analyzed only that bridge bundle; its graph was partial, the bundle was not executed, and it did not reveal the model or the current runtime-selected mode. Evidence: app inventory `ev_6938ebab1ffe397893e3f93059360120176a62d752c0807669a36998b39a3e70`; static bundle analysis `ev_8705b54edd44f6b1c7e991683d2c0b481a92908c4a9e35ea67aff9ce93ec9070` (partial semantic coverage).
- REA opened the installed arm64 `libSlimCV.dylib` (SHA-256 `64661362cb0d70a850a4d3c8ad014311a8bf14720ea8f6ebb43cd3dfd29c8144`). Its observed native string/procedure inventory contains separate `Segmentation`, `BackgroundBlur`, and `BackgroundReplacement` labels; person/video segmentation factory symbols; and `Blur3x3`/`CreateBlurProcessor` symbols. The `CreateVideoSegmentation` wrapper decompiles into an internal segmentation factory, but this does not recover SlimCore's selected model, full processing graph, or runtime behavior. Evidence: strings `ev_32491e377f2ec05949bffd78af3273f7a5c28389be1128a9857524dd1c8716e`; procedures `ev_6f8a09f5c01b8de57020a982095414c8ac00bf0300ed64bf97953cb825cb9127`; decompiled wrapper `ev_f71587e56800e9e444804e7ef84cf44d9a53102a2121e4348f37731540fbdd12`.
- In this app, the macOS adapter had explicitly selected Vision `Fast`. Apple's Vision binding documentation describes `Fast` as low-accuracy segmentation, `Balanced` as high-accuracy output and `Accurate` as balanced output with matting refinement. Our compositor also expanded the R8 mask with nearest-neighbor reads. These two implementation choices are consistent with the blocky holes around hair, shoulders and the hand in the supplied screenshot; that causal attribution is an implementation-based inference, not a measurement of Teams' runtime.
- The app's background blur and image replacement are now connected through the native segmentation/compositing path. The macOS adapter now requests `Accurate`, samples the matte linearly and uses a 5×5 binomial Gaussian kernel for background blur. We have not yet confirmed the new mask quality, blur smoothness, latency or visual result on the user's camera. Keep that manual pre-join check open.
- Reverse-engineering limit: the installed Teams build delegates effect handling to SlimCore and SlimCV. The recovered symbols establish module boundaries and capabilities, not the segmentation model, model input size, mask cleanup, temporal filtering, feathering thresholds, device-effect tuning or exact implementation. Do not copy claims about Teams internals beyond these observed facts.

## Reconstruction in this app

- The pre-join page now uses the centered Teams mark, title and read-only meeting-name field, a balanced video/audio layout, camera controls attached to the preview, audio mode radio rows, right-aligned join actions, and a centered help link.
- The preview keeps the existing native capture and GPU-rendered frame path. Camera-off uses the same preview geometry.
- The background catalog and image cache feed native person segmentation and Metal compositing for background blur and image replacement. The supplied screenshots showed poor person/background separation and an irregular plant blur; the higher-accuracy matte, linear mask sampling and Gaussian blur are the current corrections, pending manual validation.
- Camera brightness and the soft-focus adjustment flow through the engine's realtime encoder and the macOS Metal adapter. Soft focus is a uniform image blur, not background segmentation. Automatic framing remains unavailable.
- Computer audio and no-audio are connected to the existing call engine. No-audio disables both microphone capture and speaker playout; the call UI prevents re-enabling audio for that call.
- Microphone and speaker selections now carry native device IDs through the join command, with name matching retained as a fallback. The default option displays the device resolved by the native device list. The microphone/speaker check uses selected devices and releases its temporary capture resources.
- Camera discovery now marks the same camera the Rust capture engine treats as system default (camera index `0`), so the selector can display the real default camera name instead of a generic placeholder while still passing an empty ID to preserve the native default-selection path.
- UI copy is in the meeting copy dictionaries for Portuguese and English; surface colors use the existing theme tokens.

## Behavior not established or not supported by the current engine

- Background blur and image replacement are implemented on macOS; their visual quality still needs the user's manual camera check. Automatic framing remains a separate feature. Teams avatar models and green-screen replacement are not currently exposed as selectable effects.
- Phone audio depends on dial-in details that the current instant-meeting adapter does not return. Room audio requires Teams Rooms discovery/integration that the call engine does not expose. Those options remain disabled instead of appearing selectable without a working route.
- The current call engine has no native titlebar accessory API for the Teams ellipsis/avatar controls. The pre-join window keeps the OS titlebar and native window controls; it does not draw substitute traffic lights or decorative titlebar actions.
- Exact hover/focus/animation behavior and computed CSS values could not be confirmed from Ghidra because the DOM is outside the native binary. The layout is reconstructed from the supplied screenshot and current app design tokens; it has not been visually measured against a live Teams session in this pass.
- The centered `TeamsBrandMark` in this app is a project SVG. The inspected native asset catalog exposed app-icon renditions, not a verified pre-join logo rendition; pixel-level logo equivalence is therefore not established.

## Validation performed

- `npm run build`
- `cargo fmt --manifest-path src-tauri/Cargo.toml --check`
- `cargo check --manifest-path src-tauri/Cargo.toml --lib`
- `cargo test --manifest-path src-tauri/Cargo.toml --lib` (73 passed)

These checks establish frontend type/build validity and Rust compilation. A live side-by-side screenshot comparison against the original Teams pre-join page was not performed in this pass.
