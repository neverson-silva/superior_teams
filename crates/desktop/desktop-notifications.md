# Desktop notification backends

This note describes the implementation in `crates/desktop` and its current
limits. It does not claim that the desktop matrix below has been visually
validated.

## Policy and dispatch

`ui/windowing/notification_policy.rs` resolves a logical corner independently
from the renderer. It reads the exact distribution `ID` from
`/etc/os-release`, desktop tokens from the XDG session variables, and Plasma's
read-only `[Notifications] PopupPosition` value in `plasmanotifyrc`.
`CloseToWidget`, an absent Plasma setting, and unknown desktops resolve to
`SystemManaged`; the app does not guess a panel or tray location.

Current fixed policies are Ubuntu GNOME `TopCenter`, generic GNOME `TopRight`,
and Cinnamon, Deepin, Zorin, and LXQt `BottomRight`. Windows uses `BottomRight`.
macOS keeps its existing notification adapter and behavior.

Windows and Linux try the existing GPUI notification surface when a fixed
position is known. On Wayland, GPUI uses Layer Shell. If that surface cannot be
created, Linux starts a lazy GTK4 helper with `GDK_BACKEND=x11` in the helper
process only. The helper obtains the mapped GDK X11 surface, moves its XID with
`XMoveWindow`, and raises it, following the technique in the supplied GTK4
demonstration. The main GPUI process keeps its current Wayland backend.

The helper uses a bounded asynchronous line protocol, is reused while needed,
and is shut down with the desktop notification service. If system Python, GTK4,
GDK X11, the XWayland display, or positioning is unavailable, the retained
sanitized notification goes to FastFrame. For `SystemManaged`, FastFrame is
selected directly. The helper receives only the notice after the engine has
removed hidden message previews; quick reply is sent back through the existing
desktop interaction handler. Its colors come from the active Superior Teams
theme tokens.

FastFrame is pinned to upstream revision
`f142683166d072838277c8502e83786d492c00b2` (v0.20.0). One lazy client owns its
bounded worker and notification handles per process. Its Linux backend uses
`org.freedesktop.Notifications`; Windows uses the native toast service. The
Linux D-Bus task that remains in this crate is only for the Unity launcher
badge.

## Privacy and actions

For chat-message notices with previews disabled, the notification engine
replaces the title/body before choosing a backend and removes the reply action.
The native adapter enforces the same body rule again and never forwards the
reply action, because the native API has no inline text entry. Native open,
read, hide, and incoming-call actions continue through the existing event
handler when the platform reports them.

## Compatibility limits

| Environment | Current behavior | Validation |
| --- | --- | --- |
| Windows | GPUI custom surface; FastFrame native toast if opening the custom window fails | Cross-check attempted; MinGW C compiler is missing |
| Linux X11 | GPUI custom surface; FastFrame Freedesktop fallback on custom failure | Linux compile only |
| Wayland with Layer Shell | GPUI Layer Shell custom surface; GTK4/XWayland helper after a Layer Shell creation failure; FastFrame after helper failure | Linux compile only |
| GNOME Wayland | GTK4/XWayland helper after the unsupported Layer Shell surface fails; FastFrame if helper startup or placement fails | No visual test in this run |
| KDE Plasma | Reads fixed `PopupPosition`; `CloseToWidget` delegates to the native service | No Plasma runtime test in this run |
| Unknown Linux desktop | FastFrame owns placement | No runtime test in this run |
| macOS | Existing UserNotifications implementation | Untouched by this change |

The helper is optional at runtime, so GTK4/GDK X11 are not linked into the main
executable and no package installation or privilege escalation is requested.
It currently chooses the first GDK monitor and uses fixed panel margins; it does
not inspect the active app monitor, panel work area, per-monitor scale, or later
monitor changes. Those details need visual validation and follow-up work for
multi-monitor setups. The XDG Portal Notification API is not implemented;
FastFrame currently provides the Freedesktop D-Bus fallback.

The FastFrame worker is started only when the first native fallback is needed.
The GTK4 helper starts only after a Layer Shell failure and uses one child
process for subsequent notifications. Resource usage and visual behavior were
not measured on Windows or alternate Linux desktops; the Linux compile confirms
API compatibility only. The notification unit test target is currently blocked
by unrelated GPUI test imports in `ui/chat/chat_list_item.rs`.
