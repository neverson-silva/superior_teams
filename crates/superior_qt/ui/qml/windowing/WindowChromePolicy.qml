import QtQuick

QtObject {
    readonly property bool isMacOS: Qt.platform.os === "osx"
    readonly property bool isWindows: Qt.platform.os === "windows"
    readonly property bool usesNativeCaption: isMacOS || isWindows
    readonly property bool usesClientSideFallback: !usesNativeCaption
    readonly property bool needsResizeHandles: usesClientSideFallback

    // macOS keeps AppKit's titlebar buttons and removes only its separate
    // titlebar background. Windows keeps the full native frame and expands the
    // client area beneath the caption buttons. Linux lacks a portable Qt
    // expanded-client-area implementation, so it uses the documented CSD
    // fallback in the main QML titlebar.
    readonly property int windowFlags: isMacOS
        ? Qt.Window | Qt.ExpandedClientAreaHint | Qt.NoTitleBarBackgroundHint
        : isWindows
            ? Qt.Window | Qt.ExpandedClientAreaHint
            : Qt.Window | Qt.FramelessWindowHint

    // The app identity remains set on QGuiApplication; the native window does
    // not draw a second caption title beside the integrated toolbar.
    readonly property string windowTitle: ""
}
