import QtQuick
import "../"

Item {
    id: root
    required property bool dark
    required property var hostWindow
    property string themeVariant: "dark"
    property bool active: false
    required property bool startupReady
    required property int startupStage
    required property var catalog
    signal finished()
    property double readySince: 0
    Theme { id: designTheme; dark: root.dark; variant: root.themeVariant }
    property color ink: designTheme.startupInk
    property color muted: designTheme.startupMuted
    property color canvas: designTheme.startupCanvas
    property color canvas2: designTheme.startupCanvas2
    property color brand: designTheme.startupBrand
    property color brandSoft: designTheme.startupBrandSoft
    property color track: designTheme.startupTrack
    property color footnote: designTheme.startupFootnote
    property var statuses: [catalog["startup.statuses.restoring-session"], catalog["startup.statuses.connecting-microsoft"], catalog["startup.statuses.syncing-catalog"], catalog["startup.statuses.opening-saved-chats"]]
    anchors.fill: parent
    z: 200

    Rectangle {
        anchors.fill: parent
        radius: 18
        antialiasing: true
        color: root.canvas
        gradient: Gradient {
            GradientStop { position: 0; color: root.canvas }
            GradientStop { position: 1; color: root.canvas2 }
        }
    }
    Rectangle {
        width: 280; height: 280; radius: 140
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: -30
        color: root.brand
        opacity: root.dark ? 0.075 : 0.055
        SequentialAnimation on scale {
            loops: Animation.Infinite
            NumberAnimation { to: 1.08; duration: 1500; easing.type: Easing.InOutSine }
            NumberAnimation { to: 1; duration: 1500; easing.type: Easing.InOutSine }
        }
    }
    Column {
        width: 380
        anchors.centerIn: parent
        spacing: 0
        Image {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 76; height: 76
            source: "../assets/microsoft-teams-startup.png"
            sourceSize.width: 152; sourceSize.height: 152
            fillMode: Image.PreserveAspectFit
            smooth: true
            SequentialAnimation on scale {
                NumberAnimation { from: 0.965; to: 1; duration: 680; easing.type: Easing.OutCubic }
            }
        }
        Item { width: 1; height: 14 }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "SuperiorTeams"
            color: root.ink
            font.pixelSize: 29
            font.weight: Font.DemiBold
            font.letterSpacing: -1.6
        }
        Item { width: 1; height: 8 }
        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: root.catalog["startup.tagline"]
            color: root.muted
            font.pixelSize: 12
        }
        Item { width: 1; height: 34 }
        Item {
            anchors.horizontalCenter: parent.horizontalCenter
            width: 276; height: 38
            Rectangle { anchors.top: parent.top; width: parent.width; height: 5; radius: 3; color: root.track; clip: true
                Rectangle {
                    width: parent.width * 0.34; height: parent.height; radius: 3
                    gradient: Gradient { orientation: Gradient.Horizontal
                        GradientStop { position: 0; color: root.brandSoft }
                        GradientStop { position: 1; color: root.brand }
                    }
                    NumberAnimation on x { from: -width; to: parent.width; duration: 1700; loops: Animation.Infinite; easing.type: Easing.InOutCubic }
                }
            }
            Text {
                anchors.top: parent.top; anchors.topMargin: 14
                anchors.horizontalCenter: parent.horizontalCenter
                text: root.statuses[Math.max(0, Math.min(root.startupStage, root.statuses.length - 1))]
                color: root.muted; font.pixelSize: 11
                opacity: 1
                Behavior on opacity { NumberAnimation { duration: 140 } }
            }
        }
        Item { width: 1; height: 16 }
        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 7
            Rectangle { width: 6; height: 6; radius: 3; color: root.brand }
            Text { text: root.catalog["startup.provider"]; color: root.footnote; font.pixelSize: 10; font.letterSpacing: 0.1 }
        }
    }

    Timer {
        interval: 80; repeat: true; running: root.visible && root.active && root.startupReady
        onTriggered: {
            if (root.readySince === 0) root.readySince = Date.now()
            if (Date.now() - root.readySince >= 650) { stop(); root.finished() }
        }
    }
    onStartupReadyChanged: root.readySince = startupReady ? Date.now() : 0
    onActiveChanged: if (!active) root.readySince = 0; else if (startupReady) root.readySince = Date.now()
    MouseArea {
        anchors.fill: parent
        anchors.topMargin: 44
        acceptedButtons: Qt.LeftButton
        cursorShape: pressed ? Qt.ClosedHandCursor : Qt.OpenHandCursor
        onPressed: root.hostWindow.startSystemMove()
    }
    Behavior on opacity { NumberAnimation { duration: 190 } }
}
