import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import ".."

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
    property bool busy: false
    opacity: 0
    Theme { id: designTheme; dark: root.dark; variant: root.themeVariant }
    property color ink: designTheme.startupInk
    property color muted: designTheme.startupMuted
    property color brand: designTheme.startupBrand
    property color brandHover: designTheme.startupBrandHover
    signal authenticated()

    onVisibleChanged: if (visible) { opacity = 0; welcomeEnter.restart() }
    NumberAnimation {
        id: welcomeEnter
        target: root; property: "opacity"; from: 0; to: 1; duration: 220; easing.type: Easing.OutCubic
    }

    ColumnLayout { anchors.fill: parent; spacing: 0
        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 44; color: designTheme.startupHeader; border.color: designTheme.line
            RowLayout { anchors.fill: parent; anchors.leftMargin: 18; anchors.rightMargin: 10
                Image { source: "../assets/microsoft-teams-startup.png"; sourceSize.width: 24; sourceSize.height: 24; Layout.preferredWidth: 18; Layout.preferredHeight: 18 }
                Text { text: "SuperiorTeams · " + root.catalog["startup.provider"]; color: root.muted; font.pixelSize: 10; Layout.fillWidth: true }
                ToolButton { text: "×"; onClicked: { root.close(); root.authenticated() } }
            }
        }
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
                Button { Layout.alignment: Qt.AlignHCenter; Layout.preferredWidth: 250; Layout.preferredHeight: 42; text: root.busy ? root.catalog["startup.signingIn"] : root.catalog["startup.signIn"]; highlighted: true; enabled: !root.busy; onClicked: { root.busy = true; signInTimer.start() } }
                Text { Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 18; text: root.busy ? root.catalog["startup.signingIn"] : root.catalog["startup.provider"]; color: root.muted; font.pixelSize: 10 }
                Item { Layout.preferredHeight: 34 }
                RowLayout { Layout.alignment: Qt.AlignHCenter; spacing: 7
                    Rectangle { width: 6; height: 6; radius: 3; color: root.brand }
                    Text { text: root.catalog["startup.provider"]; color: root.muted; font.pixelSize: 10 }
                }
            }
        }
    }
    Timer { id: signInTimer; interval: 700; onTriggered: { root.busy = false; root.close(); root.authenticated() } }
}
