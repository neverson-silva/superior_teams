import QtQuick
import QtQuick.Window
import QtCore
import "splash"
import "i18n"

// This is the first native window created by the application. The app window
// is a separate top-level window and is created only after the splash finishes.
Window {
    id: splashWindow
    width: 520
    height: 390
    x: uiSettings.windowGeometrySaved
        ? uiSettings.windowX + Math.round((uiSettings.windowWidth - width) / 2)
        : Screen.virtualX + Math.round((Screen.width - width) / 2)
    y: uiSettings.windowGeometrySaved
        ? uiSettings.windowY + Math.round((uiSettings.windowHeight - height) / 2)
        : Screen.virtualY + Math.round((Screen.height - height) / 2)
    // Let the native platform create a splash surface so the OS supplies its
    // own window outline and rounded corners instead of a QML-painted radius.
    flags: Qt.SplashScreen | Qt.WindowStaysOnTopHint
    color: "transparent"
    visible: true
    title: "Superior Teams — Inicialização"

    Settings {
        id: uiSettings
        category: "SuperiorTeams"
        property string themeChoice: ""
        property bool darkTheme: true
        property string localeChoice: "Sistema"
        property bool windowGeometrySaved: false
        property int windowX: 0
        property int windowY: 0
        property int windowWidth: 1440
        property int windowHeight: 900
    }
    property string resolvedTheme: ["dark", "light", "classic", "highContrast", "system"].includes(uiSettings.themeChoice)
        ? uiSettings.themeChoice
        : uiSettings.darkTheme ? "dark" : "light"
    property bool dark: resolvedTheme === "system"
        ? Qt.styleHints.colorScheme !== Qt.Light
        : resolvedTheme === "dark" || resolvedTheme === "highContrast"
    property string localeCode: {
        const preference = ({ "Português (Brasil)": "pt-BR", "Español": "es", "English (United States)": "en-US", "Français": "fr", "system": "Sistema" })[uiSettings.localeChoice] || uiSettings.localeChoice
        if (["pt-BR", "es", "en-US", "fr"].includes(preference)) return preference
        const system = Qt.locale().name.replace("_", "-").toLowerCase()
        if (system.startsWith("es")) return "es"
        if (system.startsWith("fr")) return "fr"
        if (system.startsWith("en")) return "en-US"
        return "pt-BR"
    }

    MessageCatalog { id: messageCatalog }
    Component { id: appWindowComponent; AppWindow {} }
    property bool splashClosing: false
    property var appWindowInstance: null

    Component.onCompleted: {
        raise()
        requestActivate()
    }

    StartupSplash {
        anchors.fill: parent
        hostWindow: splashWindow
        dark: splashWindow.dark
        themeVariant: splashWindow.resolvedTheme
        catalog: messageCatalog.catalogs[splashWindow.localeCode]
        opacity: splashWindow.splashClosing ? 0 : 1
        visible: opacity > 0
        onFinished: {
            splashWindow.splashClosing = true
            closeSplashTimer.start()
        }
    }

    Timer {
        id: closeSplashTimer
        interval: 205
        onTriggered: {
            splashWindow.appWindowInstance = appWindowComponent.createObject(null)
            if (!splashWindow.appWindowInstance) return
            splashWindow.appWindowInstance.raise()
            splashWindow.appWindowInstance.requestActivate()
            splashWindow.close()
        }
    }
}
