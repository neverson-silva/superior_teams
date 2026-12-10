#include <QtWebEngineQuick/QtWebEngineQuick>
#include <QByteArray>
#include <QColorSpace>
#include <QSurfaceFormat>
#include <QtGlobal>

extern "C" void initialize_qt_webengine() {
    // UI colors and image masks are authored as sRGB tokens (as in the Tauri
    // CSS). Request an sRGB-capable default framebuffer before native surfaces
    // are created so Qt composites those colors in the intended space.
    QSurfaceFormat surfaceFormat = QSurfaceFormat::defaultFormat();
    surfaceFormat.setColorSpace(QColorSpace(QColorSpace::SRgb));
    QSurfaceFormat::setDefaultFormat(surfaceFormat);
#if defined(Q_OS_MACOS)
    // Chromium's GPU surface is not imported into the Qt Quick Metal surface
    // reliably on macOS. Keep Qt Quick accelerated, but render the short-lived
    // authentication page in software so its WebEngine texture is composited.
    QByteArray chromiumFlags = qgetenv("QTWEBENGINE_CHROMIUM_FLAGS");
    if (!chromiumFlags.contains("--disable-gpu")) {
        if (!chromiumFlags.isEmpty())
            chromiumFlags.append(' ');
        chromiumFlags.append("--disable-gpu");
        qputenv("QTWEBENGINE_CHROMIUM_FLAGS", chromiumFlags);
    }
#endif
    QtWebEngineQuick::initialize();
}
