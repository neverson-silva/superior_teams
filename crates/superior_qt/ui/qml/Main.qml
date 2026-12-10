import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Window
import QtCore
import Superior.Teams.Backend 1.0
import "splash"
import "i18n"

import "meeting"
import "auth"
import "chat"
import "teams"
import "settings"
import "calendar"
import "search"
import "navigation"
import "windowing"
import "chat/ChatListMockData.js" as ChatListMockData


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
    // Keep the splash as its own topmost window, but remove the platform's
    // square popup frame so the transparent rounded surface below reaches the
    // compositor without a rectangular outline.
    flags: Qt.SplashScreen | Qt.WindowStaysOnTopHint | Qt.FramelessWindowHint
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

    Connections {
        target: AppBackend
        function onAuthStateChanged() {
            if (AppBackend.authState === 1 || AppBackend.authState === 3) {
                splashWindow.visible = false
                authWindow.show()
                authWindow.raise()
                authWindow.requestActivate()
            } else if (AppBackend.authState === 2) {
                authWindow.close()
                splashWindow.visible = true
                splashWindow.raise()
                splashWindow.requestActivate()
            }
        }
    }

    Component.onCompleted: {
        raise()
        requestActivate()
        AppBackend.initialize()
    }

    StartupSplash {
        anchors.fill: parent
        hostWindow: splashWindow
        dark: splashWindow.dark
        themeVariant: splashWindow.resolvedTheme
        catalog: messageCatalog.catalogs[splashWindow.localeCode]
        active: AppBackend.authState === 2
        startupReady: AppBackend.startupReady
        startupStage: AppBackend.startupStage
        opacity: splashWindow.splashClosing ? 0 : 1
        visible: opacity > 0
        onFinished: {
            if (AppBackend.authState !== 2) return
            splashWindow.splashClosing = true
            closeSplashTimer.start()
        }
    }

    AuthenticationWindow {
        id: authWindow
        dark: splashWindow.dark
        themeVariant: splashWindow.resolvedTheme
        catalog: messageCatalog.catalogs[splashWindow.localeCode]
        transientParent: splashWindow
        onCancelled: Qt.quit()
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
