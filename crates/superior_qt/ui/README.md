# Superior Teams Qt UI

Native desktop interface authored in Qt Quick/QML and launched by the Rust
development runner. The runner watches QML files and image assets recursively;
editing one restarts the native Qt Quick window for a fast visual feedback loop.

## Requirements

- Rust stable (edition 2024)
- Qt 6.9 or newer with Qt Quick and Qt Quick Controls
- Qt development tools and libraries discoverable by `cxx-qt-build`

## Run

```sh
cargo run
```

The Rust binary hosts Qt through CXX-Qt (`QGuiApplication` and
`QQmlApplicationEngine`). Its development runner watches the QML sources and
assets, then restarts that Rust-hosted Qt window when a file changes.

All sample people, conversations, messages and calendar events are local demo
data. UI actions only update local QML models. There is no web frontend,
TypeScript, Tauri bridge, backend service, or external integration in this app.

The `qml/assets/fluent` directory contains the Fluent System Icons variants
used by the original UI, sourced from `@fluentui/react-icons` 2.0.347. The
manifest records each icon and its original use; the Microsoft MIT license is
included alongside the assets.

## Themes

The first-run theme is **Dark**. The appearance setting persists one of five
choices: Dark, Light, Classic, High contrast, or Automatic. Automatic follows
Qt's `styleHints.colorScheme` and updates the resolved palette when the system
scheme changes. The preference is stored with the app's Qt settings.
The prior `darkTheme` boolean is migrated on first launch: a saved Light choice
remains Light, and new installations default to Dark.

`qml/Theme.qml` is the semantic color-token source for QML. Components should
receive the shared theme object (or colors derived from it) instead of adding
their own light/dark color conditionals. Theme variants preserve semantic
colors for content such as presence and reactions, while changing interface
surfaces, text, borders, controls, and icons as appropriate.

## Window chrome

`qml/windowing/WindowChromePolicy.qml` is the single policy for the main
window's platform decorations. The custom 44-point toolbar is the first row of
the expanded client area; the sidebar and conversation layout follow it in the
same `ColumnLayout`. The search field is centered in symmetric layout columns,
while the profile and platform caption controls occupy the trailing column.

- **macOS:** Qt keeps the AppKit `NSWindow` frame and its native traffic
  lights. `ExpandedClientAreaHint` and `NoTitleBarBackgroundHint` let the QML
  toolbar share the titlebar surface without a second caption strip. The
  window has no visible native title text. Window corners, shadow, button
  hover, and fullscreen remain system-owned. Since Qt's expanded client area
  receives titlebar pointer events as client input, the Rust startup reads
  `AppleActionOnDoubleClick` from the global macOS preferences and the drag
  region uses Qt's system move operation; Zoom/Minimize/None follow that
  preference (missing value uses macOS's default Zoom action). The preference
  is read at startup; changing it while the app is open takes effect after
  restarting the app.
- **Windows:** Qt keeps the native frame, caption buttons, resizing, and
  Snap Layouts. `ExpandedClientAreaHint` places the toolbar in the client area
  around the native caption controls; system move requests handle dragging.
- **Linux:** Qt 6.12 does not provide the expanded-client-area titlebar
  integration for Linux compositors. To keep a single visual row, this build
  uses a client-side decoration fallback with window-manager move and resize
  requests. The minimize/maximize/close controls are QML controls on this
  fallback. Server-side decorations and compositor-provided corner radii are
  not portable in this mode; the app does not hard-code a window corner
  radius. X11, Wayland, KDE, and GNOME behavior still needs validation on their
  respective desktops.

The current development host is macOS 27.2 with Qt 6.12 and an application
binary built against the macOS 27.2 SDK. Windows and Linux behavior has not
been runtime-validated from this host.
