import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtWebEngine
import ".."
import "../i18n/BackendIssue.js" as BackendIssue
import Superior.Teams.Backend 1.0

Window {
    id: root
    width: 520; height: 590; minimumWidth: 480; minimumHeight: 540
    title: "SuperiorTeams · " + root.catalog["startup.connectTitle"]
    modality: Qt.ApplicationModal
    color: designTheme.startupCanvas
    palette.window: designTheme.startupCanvas
    palette.windowText: designTheme.startupInk
    palette.base: designTheme.surface1
    palette.alternateBase: designTheme.surface2
    palette.text: designTheme.startupInk
    palette.button: designTheme.surface2
    palette.buttonText: designTheme.startupInk
    palette.highlight: designTheme.startupBrand
    palette.highlightedText: designTheme.startupOnBrand
    palette.placeholderText: designTheme.startupMuted
    property bool dark: true
    property string themeVariant: "dark"
    required property var catalog
    readonly property bool busy: AppBackend.busy
    readonly property int authErrorCode: AppBackend.authErrorCode
    readonly property string authUrl: AppBackend.authUrl
    opacity: 0
    Theme { id: designTheme; dark: root.dark; variant: root.themeVariant }
    property color ink: designTheme.startupInk
    property color muted: designTheme.startupMuted
    property color brand: designTheme.startupBrand
    property color brandHover: designTheme.startupBrandHover
    signal authenticated()
    signal cancelled()

    function isMicrosoftCallback(value) {
        const target = String(value).toLowerCase()
        const callback = "https://login.microsoftonline.com/common/oauth2/nativeclient"
        return target === callback || target.startsWith(callback + "?") || target.startsWith(callback + "#")
    }

    function authErrorMessage() {
        if (AppBackend.startupError.length > 0) return BackendIssue.format(AppBackend.startupError, root.catalog)
        if (authErrorCode === 3) return root.catalog["startup.errors.auth_timeout"]
        if (authErrorCode === 4) return root.catalog["startup.errors.auth_cancelled"]
        if (authErrorCode === 5) return root.catalog["startup.errors.auth_required"]
        if (authErrorCode === 6) return root.catalog["startup.errors.local_account_read_timeout"]
        if (authErrorCode === 7) return root.catalog["startup.errors.browser_unavailable"]
        if (authErrorCode > 0) return root.catalog["startup.genericError"]
        return ""
    }

    Connections {
        target: AppBackend
        function onAuthUrlChanged() {
            if (root.authUrl.length > 0) {
                if (!microsoftLogin.visible) {
                    microsoftLogin.show()
                }
                if (microsoftLogin.url.toString() !== root.authUrl) {
                    microsoftLogin.callbackStarted = false
                    microsoftLogin.url = root.authUrl
                }
                microsoftLogin.raise()
                microsoftLogin.requestActivate()
            } else {
                microsoftLogin.close()
            }
        }
        function onAuthStateChanged() {
            if (AppBackend.authState === 2) {
                root.close()
                root.authenticated()
            }
        }
    }

    Window {
        id: microsoftLogin
        visible: false
        width: 460; height: 590
        minimumWidth: 460; maximumWidth: 460
        minimumHeight: 590; maximumHeight: 590
        title: "Entrar com a Microsoft"
        modality: Qt.ApplicationModal
        transientParent: root
        color: "#ffffff"
        property url url: ""
        property bool callbackStarted: false
        property bool pageLoadFailed: false
        readonly property var webView: loginWebViewLoader.item

        onClosing: function(close) {
            if (!callbackStarted && root.authUrl.length > 0)
                AppBackend.cancel_sign_in()
        }

        Timer {
            id: authPageTimeout
            interval: 30000
            repeat: false
            running: microsoftLogin.webView !== null
                && microsoftLogin.webView.loading
                && microsoftLogin.visible
            onTriggered: {
                if (!microsoftLogin.webView || !microsoftLogin.webView.loading) return
                microsoftLogin.pageLoadFailed = true
                microsoftLogin.webView.stop()
            }
        }

        Loader {
            id: loginWebViewLoader
            anchors.fill: parent
            active: microsoftLogin.visible
            sourceComponent: Component {
                WebEngineView {
                    id: loginWebView
                    anchors.fill: parent
                    url: microsoftLogin.url
                    onLoadingChanged: function(request) {
                        if (request.status === WebEngineView.LoadStartedStatus) {
                            microsoftLogin.pageLoadFailed = false
                            authPageTimeout.restart()
                        } else if (request.status === WebEngineView.LoadSucceededStatus) {
                            authPageTimeout.stop()
                            microsoftLogin.pageLoadFailed = false
                        } else if (request.status === WebEngineView.LoadFailedStatus
                                   || request.status === WebEngineView.LoadStoppedStatus) {
                            authPageTimeout.stop()
                            if (!microsoftLogin.callbackStarted)
                                microsoftLogin.pageLoadFailed = true
                        }
                    }
                    onNavigationRequested: function(request) {
                        const target = String(request.url)
                        if (root.isMicrosoftCallback(request.url)) {
                            request.reject()
                            if (!microsoftLogin.callbackStarted) {
                                microsoftLogin.callbackStarted = true
                                AppBackend.complete_sign_in(target)
                            }
                        } else if (!target.toLowerCase().startsWith("https://")) {
                            request.reject()
                        }
                    }
                    onNewWindowRequested: function(request) { /* Block unexpected popup windows. */ }
                }
            }
        }

        Rectangle {
            anchors.fill: parent
            visible: (microsoftLogin.webView !== null && microsoftLogin.webView.loading)
                || microsoftLogin.pageLoadFailed
            color: "#ffffff"

            ColumnLayout {
                anchors.centerIn: parent
                width: Math.min(parent.width - 48, 360)
                spacing: 14

                BusyIndicator {
                    Layout.alignment: Qt.AlignHCenter
                    running: microsoftLogin.webView !== null
                        && microsoftLogin.webView.loading
                        && !microsoftLogin.pageLoadFailed
                    visible: running
                }

                Text {
                    Layout.fillWidth: true
                    text: microsoftLogin.pageLoadFailed
                        ? root.catalog["startup.genericError"]
                        : root.catalog["startup.signingIn"]
                    color: "#4b4b4b"
                    font.pixelSize: 14
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                }

                Button {
                    Layout.alignment: Qt.AlignHCenter
                    visible: microsoftLogin.pageLoadFailed
                    text: root.catalog["startup.retry"]
                    onClicked: {
                        microsoftLogin.pageLoadFailed = false
                        authPageTimeout.restart()
                        if (microsoftLogin.webView) microsoftLogin.webView.reload()
                    }
                }
            }
        }

        /*
         * Keep the Chromium view out of the restored-session path. QtWebEngine
         * starts renderer and graphics infrastructure when a view is created,
         * even while its containing window is hidden.
         */
    }

    onVisibleChanged: if (visible) { opacity = 0; welcomeEnter.restart() }
    NumberAnimation {
        id: welcomeEnter
        target: root; property: "opacity"; from: 0; to: 1; duration: 220; easing.type: Easing.OutCubic
    }

    ColumnLayout { anchors.fill: parent; spacing: 0
        Item { Layout.fillWidth: true; Layout.fillHeight: true
            Rectangle { anchors.fill: parent; color: designTheme.startupCanvas; gradient: Gradient {
                GradientStop { position: 0; color: designTheme.startupCanvas }
                GradientStop { position: 1; color: designTheme.startupCanvas2 }
            } }
            ColumnLayout { anchors.centerIn: parent; width: 380; spacing: 0
                Image { Layout.alignment: Qt.AlignHCenter; Layout.preferredWidth: 76; Layout.preferredHeight: 76; source: "../assets/microsoft-teams-startup.png"; sourceSize.width: 152; sourceSize.height: 152; fillMode: Image.PreserveAspectFit }
                Item { Layout.preferredHeight: 20 }
                Text { Layout.alignment: Qt.AlignHCenter; text: "SuperiorTeams"; color: root.ink; font.pixelSize: 29; font.weight: Font.DemiBold; font.letterSpacing: -1.5 }
                Item { Layout.preferredHeight: 24 }
                Text { Layout.alignment: Qt.AlignHCenter; text: root.catalog["startup.connectTitle"]; color: root.ink; font.pixelSize: 16; font.weight: Font.DemiBold }
                Text { Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 9; Layout.maximumWidth: 320; text: root.catalog["startup.connectBody"]; color: root.muted; font.pixelSize: 12; lineHeight: 1.45; wrapMode: Text.Wrap; horizontalAlignment: Text.AlignHCenter }
                Item { Layout.preferredHeight: 24 }
                Button {
                    id: signInButton
                    Layout.alignment: Qt.AlignHCenter
                    Layout.preferredWidth: 250
                    Layout.preferredHeight: 42
                    text: root.busy ? (AppBackend.authState === 3
                        ? root.catalog["startup.busy"] : root.catalog["startup.signingIn"])
                        : root.authErrorCode === 8 ? root.catalog["startup.retry"]
                        : root.catalog["startup.signIn"]
                    font.pixelSize: 12
                    font.weight: Font.DemiBold
                    highlighted: true
                    hoverEnabled: true
                    enabled: !root.busy
                    onClicked: {
                        if (root.authErrorCode === 8) AppBackend.retry_startup()
                        else AppBackend.sign_in()
                    }
                    HoverHandler {
                        acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
                        cursorShape: Qt.PointingHandCursor
                    }
                    background: Rectangle {
                        radius: 8
                        color: !signInButton.enabled ? Qt.darker(root.brand, 1.15)
                            : signInButton.hovered ? root.brandHover : root.brand
                        opacity: signInButton.enabled ? 1 : 0.65
                        border.width: signInButton.activeFocus ? 2 : 0
                        border.color: designTheme.startupFocus
                        Behavior on color { ColorAnimation { duration: 160 } }
                        Behavior on opacity { NumberAnimation { duration: 160 } }
                    }
                }
                Text { Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 12; Layout.maximumWidth: 330; visible: root.authErrorCode > 0; text: root.authErrorMessage(); color: designTheme.danger; font.pixelSize: 11; wrapMode: Text.Wrap; horizontalAlignment: Text.AlignHCenter }
                Text { Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 18; text: root.busy ? root.catalog["startup.signingIn"] : root.catalog["startup.provider"]; color: root.muted; font.pixelSize: 10 }
                Item { Layout.preferredHeight: 34 }
                RowLayout { Layout.alignment: Qt.AlignHCenter; spacing: 7
                    Rectangle { width: 6; height: 6; radius: 3; color: root.brand }
                    Text { text: root.catalog["startup.provider"]; color: root.muted; font.pixelSize: 10 }
                }
            }
        }
    }
}
