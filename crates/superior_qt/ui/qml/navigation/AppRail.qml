import QtQuick
import QtQuick.Controls
import QtQuick.Effects
import QtQuick.Layouts
import "../"

Item {
    id: root

    required property var theme
    required property var translate
    required property var labelFor
    required property string page
    required property bool dark

    signal navigateRequested(string destination)
    signal externalRequested(string service)

    implicitWidth: 66

    Rectangle {
        anchors.fill: parent
        color: root.theme.appRailMaterial

        ColumnLayout {
            anchors.fill: parent
            anchors.topMargin: 12
            anchors.bottomMargin: 10
            spacing: 6

            Repeater {
                model: [
                    { name: "Viva Engage", asset: "VivaEngage", icon: "", selectedIcon: "", action: "external" },
                    { name: "Atividade", asset: "Activity", icon: "Alert24Regular", selectedIcon: "Alert24Filled", action: "none" },
                    { name: "Equipes", asset: "Teams", icon: "PeopleTeam24Regular", selectedIcon: "PeopleTeam24Filled", action: "navigate" },
                    { name: "Calendário", asset: "Calendar", icon: "CalendarMonth24Regular", selectedIcon: "CalendarMonth24Filled", action: "navigate" },
                    { name: "Chat", asset: "Chat", icon: "Chat24Regular", selectedIcon: "Chat24Filled", action: "navigate" },
                    { name: "Chamadas", asset: "Calls", icon: "Call24Regular", selectedIcon: "Call24Regular", action: "none" },
                    { name: "OneDrive", asset: "OneDrive", icon: "", selectedIcon: "", action: "external" }
                ]
                delegate: Item {
                    id: railDelegate
                    required property var modelData
                    readonly property bool selected: modelData.action === "navigate" && root.page === modelData.name
                    Layout.fillWidth: true
                    Layout.preferredHeight: 44
                    Accessible.role: Accessible.Button
                    Accessible.name: root.labelFor(modelData.name)

                    Rectangle {
                        anchors.fill: parent
                        anchors.leftMargin: 6
                        anchors.rightMargin: 6
                        radius: 6
                        color: railHit.containsMouse ? root.theme.surface2 : "transparent"
                    }
                    Rectangle {
                        width: 3; height: 28; radius: 2
                        color: root.theme.brandBright
                        anchors.left: parent.left
                        anchors.verticalCenter: parent.verticalCenter
                        visible: parent.selected
                    }
                    Image {
                        id: railIconMask
                        visible: modelData.asset.length > 0 && (modelData.name === "Chat" ? parent.selected : !parent.selected)
                        anchors.centerIn: parent
                        width: 30; height: 30
                        source: visible ? "../assets/app-rail/" + modelData.asset + ".png" : ""
                        sourceSize.width: 48; sourceSize.height: 48
                        fillMode: Image.PreserveAspectFit
                        smooth: true
                    }
                    MultiEffect {
                        visible: railIconMask.visible
                        source: railIconMask
                        anchors.centerIn: parent
                        width: railIconMask.width; height: railIconMask.height
                        colorization: 1
                        colorizationColor: parent.selected ? root.theme.brandBright : root.theme.muted
                    }
                    FluentIcon {
                        visible: modelData.icon.length > 0 && (parent.selected || modelData.asset.length === 0 || modelData.name === "Chat") && !(modelData.name === "Chat" && parent.selected)
                        anchors.centerIn: parent
                        name: parent.modelData.action === "navigate" && parent.selected ? parent.modelData.selectedIcon : parent.modelData.icon
                        tone: parent.selected ? "brand" : root.theme.highContrast ? "brand" : root.dark ? "muted" : "light"
                        iconSize: 24
                    }
                    Rectangle {
                        visible: modelData.name === "Atividade"
                        width: 7; height: 7; radius: 4
                        color: root.theme.railNoticeBackground
                        anchors.right: parent.right; anchors.rightMargin: 8
                        anchors.top: parent.top; anchors.topMargin: 7
                    }
                    Rectangle {
                        visible: modelData.name === "Chat"
                        width: 16; height: 16; radius: 8
                        color: root.theme.brand
                        anchors.right: parent.right; anchors.rightMargin: 5
                        anchors.top: parent.top; anchors.topMargin: 3
                        Text { anchors.centerIn: parent; text: "3"; color: root.theme.textOnAccent; font.pixelSize: 9; font.weight: Font.DemiBold }
                    }
                    StyledToolTip {
                        theme: root.theme
                        anchorItem: railDelegate
                        placement: "top"
                        text: railDelegate.modelData.action === "external"
                            ? root.translate("app-rail.openService", "Abrir {service} no navegador", { service: root.labelFor(railDelegate.modelData.name) })
                            : root.labelFor(railDelegate.modelData.name)
                        visible: railHit.containsMouse
                    }
                    MouseArea {
                        id: railHit
                        anchors.fill: parent
                        anchors.leftMargin: 5; anchors.rightMargin: 5
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            if (modelData.action === "navigate") root.navigateRequested(modelData.name)
                            else if (modelData.action === "external") root.externalRequested(root.labelFor(modelData.name))
                        }
                    }
                }
            }
            Item { Layout.fillHeight: true }
            Rectangle { Layout.alignment: Qt.AlignHCenter; width: 32; height: 1; color: root.theme.line }
            ToolButton {
                id: appsButton
                Layout.alignment: Qt.AlignHCenter; width: 44; height: 44
                icon.source: "../assets/fluent/Apps24Regular-" + (root.theme.highContrast ? "brand" : root.dark ? "muted" : "light") + ".svg"
                icon.width: 24; icon.height: 24; display: AbstractButton.IconOnly
                palette.buttonText: root.theme.muted
                StyledToolTip { theme: root.theme; anchorItem: appsButton; placement: "top"; text: root.translate("app-rail.apps", "Aplicativos"); visible: appsButton.hovered }
                HoverHandler { cursorShape: Qt.PointingHandCursor }
            }
            ToolButton {
                id: settingsButton
                Layout.alignment: Qt.AlignHCenter; width: 44; height: 44
                onClicked: root.navigateRequested("Configurações")
                icon.source: "../assets/fluent/" + (root.page === "Configurações" ? "Settings24Filled" : "Settings24Regular") + "-" + (root.page === "Configurações" ? "brand" : root.theme.highContrast ? "brand" : root.dark ? "muted" : "light") + ".svg"
                icon.width: 24; icon.height: 24; display: AbstractButton.IconOnly
                palette.buttonText: root.theme.muted
                StyledToolTip { theme: root.theme; anchorItem: settingsButton; placement: "top"; text: root.translate("app-rail.settings", "Configurações"); visible: settingsButton.hovered }
                HoverHandler { cursorShape: Qt.PointingHandCursor }
            }
        }
    }

    Rectangle {
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.right: parent.right
        width: 1
        color: root.theme.line
    }
}
