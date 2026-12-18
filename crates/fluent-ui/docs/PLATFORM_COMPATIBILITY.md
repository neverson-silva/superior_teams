# Platform Compatibility

The package pins GPUI and GPUI Platform to `=0.3.0`, matching the GPUI version
used by the Superior app. The manifest enables the same font-kit, Wayland, and
X11 features used by the existing GPUI package configuration.

The latest published GPUI crate checked for this implementation is `0.3.0`.
The app already uses that release, so this package keeps the exact version and
does not add a second GPUI backend or switch to a moving Git revision.

| Platform | Status |
| --- | --- |
| macOS | Gallery binary passed `cargo check` on the current macOS host; no native runtime or visual capture was performed. |
| Linux | Manifest is configured for Wayland and X11; no Linux build or runtime check was performed. |
| Windows | GPUI dependencies are pinned; no Windows build or runtime check was performed. |

The crate does not provide custom window decorations or native appearance
observation. Those remain platform/app-shell responsibilities.
