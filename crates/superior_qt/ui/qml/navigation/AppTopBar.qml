import QtQuick
import QtQuick.Window
import QtQuick.Controls
import QtQuick.Layouts
import "../"
import "../chat"

Rectangle {
    id: root

    required property var theme
    required property bool dark
    required property var translate
    required property var hostWindow
    required property var chrome
    property string currentUserPhoto: ""
    property string currentUserInitials: "?"
    property string currentUserPresence: "unknown"
    property bool showCurrentUserPresence: false

    property alias searchText: searchField.text
    readonly property bool searchActive: searchField.activeFocus

    signal searchFocused()
    signal searchChanged(string value)
    signal searchAccepted()
    signal searchDismissed()
    signal profileRequested()

    function focusSearch() { searchField.forceActiveFocus() }
    function toggleWindowSize() {
        if (hostWindow.visibility === Window.Maximized)
            hostWindow.showNormal()
        else
            hostWindow.showMaximized()
    }

    Layout.fillWidth: true
    Layout.preferredHeight: 44
    implicitHeight: 44
    color: root.theme.appRailMaterial

    Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: 1
        color: root.theme.line
        visible: !root.chrome.isMacOS
    }

    // Expanded client content is not an AppKit titlebar hit-test region. Route
    // empty space through Qt's native system-move API on every platform.
    MouseArea {
        id: dragArea
        anchors.fill: parent
        z: 0
        visible: true
        acceptedButtons: Qt.LeftButton
        property point pressPosition
        property bool dragStarted: false

        onPressed: function(mouse) {
            pressPosition = Qt.point(mouse.x, mouse.y)
            dragStarted = false
        }
        onPositionChanged: function(mouse) {
            if (!pressed || dragStarted) return
            if (Math.hypot(mouse.x - pressPosition.x, mouse.y - pressPosition.y) < 4) return
            dragStarted = true
            root.hostWindow.startSystemMove()
        }
        onReleased: dragStarted = false
        onCanceled: dragStarted = false
        onDoubleClicked: {
            if (root.chrome.isMacOS) {
                if (root.hostWindow.macTitleBarDoubleClickAction === "minimize")
                    root.hostWindow.showMinimized()
                else if (root.hostWindow.macTitleBarDoubleClickAction === "maximize")
                    root.toggleWindowSize()
            } else {
                root.toggleWindowSize()
            }
        }
    }

    // Symmetric fill columns keep the search field centered against the full
    // window width, independent of the avatar, native caption buttons, and OS.
    RowLayout {
        anchors.fill: parent
        spacing: 0
        z: 1

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            RowLayout {
                anchors.right: parent.right
                anchors.rightMargin: 0
                anchors.verticalCenter: parent.verticalCenter
                spacing: 1

                ToolButton {
                    Layout.preferredWidth: 32
                    Layout.preferredHeight: 32
                    icon.source: "../assets/fluent/ChevronLeft20Regular-" + (root.theme.highContrast ? "brand" : root.dark ? "muted" : "light") + ".svg"
                    icon.color: "transparent"
                    icon.width: 18; icon.height: 18
                    enabled: false
                    display: AbstractButton.IconOnly
                    palette.buttonText: root.theme.muted
                    ToolTip.text: root.translate("top-bar.back", "Voltar")
                    ToolTip.visible: hovered
                }
                ToolButton {
                    Layout.preferredWidth: 32
                    Layout.preferredHeight: 32
                    icon.source: "../assets/fluent/ChevronRight20Regular-" + (root.theme.highContrast ? "brand" : root.dark ? "muted" : "light") + ".svg"
                    icon.color: "transparent"
                    icon.width: 18; icon.height: 18
                    enabled: false
                    display: AbstractButton.IconOnly
                    palette.buttonText: root.theme.muted
                    ToolTip.text: root.translate("top-bar.forward", "Avançar")
                    ToolTip.visible: hovered
                }
            }
        }

        Rectangle {
            Layout.preferredWidth: Math.min(620, Math.max(320, root.width - 540))
            Layout.preferredHeight: 32
            Layout.leftMargin: 4
            Layout.rightMargin: 4
            radius: 8
            color: root.theme.searchInputBackground
            border.color: root.theme.divider

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 12
                anchors.rightMargin: 12
                spacing: 10

                FluentIcon {
                    name: "SearchRegular"
                    tone: root.theme.highContrast ? "brand" : root.dark ? "muted" : "light"
                    iconSize: 18
                }
                TextField {
                    id: searchField
                    placeholderText: root.translate("search.flyout.search", "Pesquisar")
                    color: root.theme.appText
                    placeholderTextColor: root.theme.muted
                    font.pixelSize: 13
                    background: null
                    Layout.fillWidth: true
                    Accessible.name: root.translate("search.flyout.search", "Pesquisar")
                    onTextChanged: root.searchChanged(text)
                    onActiveFocusChanged: if (activeFocus) root.searchFocused()
                    onAccepted: if (text.trim().length) root.searchAccepted()
                    Keys.onEscapePressed: { root.searchDismissed(); focus = false }
                }
                Text {
                    text: root.chrome.isMacOS ? "⌘ E" : "Ctrl E"
                    color: root.theme.muted2
                    font.pixelSize: 11
                    visible: root.width > 680
                }
            }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            RowLayout {
                anchors.right: parent.right
                anchors.rightMargin: root.chrome.usesNativeCaption
                    ? root.SafeArea.margins.right + 10
                    : 10
                anchors.verticalCenter: parent.verticalCenter
                spacing: 4

                Rectangle {
                    id: profileAvatar
                    Layout.preferredWidth: 28
                    Layout.preferredHeight: 28
                    radius: 14
                    color: root.theme.topProfileBackground
                    Text {
                        anchors.centerIn: parent
                        visible: !profilePhoto.visible || profilePhoto.status !== Image.Ready
                        text: root.currentUserInitials
                        color: "white"
                        font.pixelSize: 10
                        font.bold: true
                    }
                    Image {
                        id: profilePhoto
                        anchors.fill: parent
                        visible: root.currentUserPhoto.length > 0
                        source: visible ? Qt.resolvedUrl(root.currentUserPhoto) : ""
                        fillMode: Image.PreserveAspectCrop
                        asynchronous: true
                        smooth: true
                        mipmap: true
                        sourceSize.width: Math.max(Math.ceil(width * Screen.devicePixelRatio), 56)
                        sourceSize.height: Math.max(Math.ceil(height * Screen.devicePixelRatio), 56)
                        layer.enabled: visible
                        layer.smooth: true
                        layer.textureSize: Qt.size(Math.ceil(width * Screen.devicePixelRatio), Math.ceil(height * Screen.devicePixelRatio))
                        layer.samplerName: "source"
                        layer.effect: CircularAvatarEffect {}
                    }
                    PresenceBadge {
                        visible: root.showCurrentUserPresence
                        width: 10
                        height: 10
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        theme: root.theme
                        presence: root.currentUserPresence
                        diameter: 10
                        ringColor: root.theme.appRailMaterial
                    }
                    MouseArea {
                        anchors.fill: parent
                        cursorShape: Qt.PointingHandCursor
                        onClicked: root.profileRequested()
                    }
                }

                Row {
                    visible: root.chrome.usesClientSideFallback
                    spacing: 2

                    ToolButton {
                        width: 40; height: 44
                        icon.source: "../assets/fluent/SubtractRegular-" + (root.theme.highContrast ? "brand" : root.dark ? "muted" : "light") + ".svg"
                        icon.width: 16; icon.height: 16
                        display: AbstractButton.IconOnly
                        palette.buttonText: root.theme.muted
                        Accessible.name: root.translate("top-bar.minimize", "Minimizar")
                        ToolTip.text: root.translate("top-bar.minimize", "Minimizar")
                        ToolTip.visible: hovered
                        onClicked: root.hostWindow.showMinimized()
                    }
                    ToolButton {
                        width: 40; height: 44
                        icon.source: "../assets/fluent/MaximizeRegular-" + (root.theme.highContrast ? "brand" : root.dark ? "muted" : "light") + ".svg"
                        icon.width: 14; icon.height: 14
                        display: AbstractButton.IconOnly
                        palette.buttonText: root.theme.muted
                        Accessible.name: root.translate("top-bar.maximize", "Maximizar")
                        ToolTip.text: root.translate("top-bar.maximize", "Maximizar")
                        ToolTip.visible: hovered
                        onClicked: root.toggleWindowSize()
                    }
                    ToolButton {
                        width: 40; height: 44
                        icon.source: "../assets/fluent/DismissRegular-" + (root.theme.highContrast ? "brand" : root.dark ? "muted" : "light") + ".svg"
                        icon.width: 16; icon.height: 16
                        display: AbstractButton.IconOnly
                        palette.buttonText: root.theme.muted
                        Accessible.name: root.translate("top-bar.close", "Fechar")
                        ToolTip.text: root.translate("top-bar.close", "Fechar")
                        ToolTip.visible: hovered
                        onClicked: root.hostWindow.close()
                    }
                }
            }
        }
    }
}
