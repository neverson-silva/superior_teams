# Incoming call desktop notification

The incoming call card is a compact desktop notification surface, not a document window. It has no title bar, resize controls, document owner or separate taskbar entry. Its logical size is 328 × 310. Closing the card dismisses presentation and stops ringing without declining the remote invitation.

## Integration

`IncomingCallSnapshot` contains presentation data, a session generation and a typed invitation kind. Signaling URLs, tokens and SDP stay outside the view. `IncomingCallRegistry` owns a maximum of four invitations, presents the first, suppresses repeats for 120 seconds, and atomically claims answer or decline. Clearing the account drops command senders. This is duplicate retention, not a protocol ringing deadline.

Incoming Trouter events 107/109 are decoded using the existing authenticated realtime endpoint. The attached invitation and its callback receiver move into `MeetingCall` on acceptance. The adapter sends an SDP answer with `acceptedCallModalities`; an invitation never creates a new meeting. Audio and camera capture start only after an explicit answer action. Transport connection events determine the connected UI state.

The received attach/acceptance/decline links are used with IC3 user authorization and FlightProxy routing, not Graph application calling endpoints. URLs are constrained to authenticated Teams signaling hosts. The session generation is checked before acceptance. An existing active call is not ended automatically to accept another invitation.

The local sound session uses the native media engine's bounded playback on macOS/Linux. Windows uses the system RingIn notification sound. The current device settings have no secondary ringer preference; output follows the selected speaker on macOS/Linux. Message preview privacy hides caller name, meeting title and avatar on the desktop. Application DND suppresses presentation and ringing.

## Platform implementation and evidence

| Capability | macOS | Windows | Linux X11 | Linux Wayland |
|---|---|---|---|---|
| Compact custom notification | Observed in debug runtime | Implemented; runtime pending | Implemented; runtime pending | Layer-shell; compositor dependent |
| Native material | AppKit behind-window material; Liquid Glass path observed | DWM transient material request; runtime pending | Solid fallback | Solid fallback |
| Solid fallback | Observed in debug runtime | Implemented; runtime pending | #1F1F1F | #1F1F1F |
| Placement | Work-area top right observed | Work-area bottom right | Desktop preference, window-manager dependent | Anchors/margins negotiated with compositor |
| No automatic focus | No focused accessibility element in runtime snapshot | Win32 NOACTIVATE/TOOLWINDOW | Best effort; WM dependent | On-demand keyboard interactivity |
| Rounded corners/shadow | AppKit clipping and native shadow | DWM rounding request; runtime pending | Compositor dependent | Compositor dependent |
| Entry/exit animation | Native opacity and translation | Content opacity | Content opacity | Content opacity |
| Answer audio/video/decline | Integrated; real call pending | Media backend availability limits apply | Real call pending | Real call pending |
| Remote cancellation/other device | Callback handling integrated; real call pending | Same controller | Same controller | Same controller |
| Accessibility | Four action buttons observed in accessibility tree | Runtime pending | Runtime pending | Runtime pending |
| Native notification fallback | On surface creation failure | On surface creation failure | On surface creation failure | Used if layer-shell creation fails |

No public API currently verifies macOS Focus status for this custom surface. Application DND and preview privacy are enforced; system Focus and lock-screen behavior still require dedicated validation. This implementation does not elevate to secure-desktop/screen-saver levels. It does not promise delivery while the process is terminated. Linux compositor blur, X11 above/skip-taskbar behavior, monitor removal and native accessibility preference changes during ringing remain to be completed or validated.

There is no invented universal ring timeout: remote end/expired callbacks and endpoint closure terminate ringing. Recovery from a lost end callback across a realtime reconnect needs additional coverage. Decline failures currently reach diagnostics and need a contextual retry presentation. Avatar display uses the existing in-memory profile cache; an additional asynchronous cache miss fetch is pending.

## Validation

Desktop compilation passed. Nine targeted tests passed with `--features test-support incoming_`; the default test invocation requires the repository’s opt-in GPUI test-support feature. Formatting, translation JSON parsing and whitespace checks passed. No protected files were modified.

## Reproducible development preview

Debug builds accept `--incoming-call-preview=direct`, `meeting`, `group`, `audio-only`, `long-name`, `solid`, `cancel`, `expired`, `elsewhere`, or `failure`. Tokens can be combined in the argument. The preview is labeled as a development simulation and never constructs authentication, realtime, call history, camera, microphone or presence services. It is compiled out of release builds. Cancellation scenarios use local presentation events and are not represented as server fixtures.

Runtime inspection observed a 328 × 310 surface at x=3096, y=46 on the available display, no focused UI element, no application document chrome, and a reported LiquidGlass native material. The first visual inspection identified missing icon variants; the controls were corrected to existing Fluent assets and explicit foreground colors. Solid fallback was inspected separately; the dismiss action reached the simulation callback with network_actions=0 and the surface closed. The evidence image records the solid layout before the final explicit icon foreground adjustment. Blur quality over varied desktop backgrounds, final animation frames, multi-monitor placement, audio playback and real incoming calls have not been validated. No CPU/RAM regression claim is made without baseline measurements.

Contract research: public upstream HEAD recorded during investigation was `cdbe248ad92d7f99c6fe702a3662ec3392ff94d0`; local implementation contracts were inspected separately. Public platform references: [AppKit behind-window blending](https://developer.apple.com/documentation/appkit/nsvisualeffectview/blendingmode-swift.enum/behindwindow), [NSGlassEffectView](https://developer.apple.com/documentation/appkit/nsglasseffectview), [DWM system backdrop](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwm_systembackdrop_type), [xdg-shell](https://wayland.app/protocols/xdg-shell).
