import QtQuick
import QtQuick.Layouts

Rectangle {
    id: root
    property string label: ""
    property string glyph: ""
    property color textColor: "white"
    property color accentColor: textColor
    property color hoverColor: "transparent"
    property bool actionEnabled: true
    signal triggered()

    Layout.fillWidth: true
    height: 34
    radius: 6
    color: actionEnabled && hitArea.containsMouse ? hoverColor : "transparent"
    opacity: actionEnabled ? 1 : 0.45

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: 9
        anchors.rightMargin: 9
        spacing: 9
        Text {
            visible: root.glyph.length > 0
            text: root.glyph
            color: root.accentColor
            font.pixelSize: 15
        }
        Text {
            Layout.fillWidth: true
            text: root.label
            color: root.textColor
            font.pixelSize: 12
            elide: Text.ElideRight
        }
    }

    MouseArea {
        id: hitArea
        anchors.fill: parent
        enabled: root.actionEnabled
        hoverEnabled: true
        cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
        onClicked: root.triggered()
    }
}
