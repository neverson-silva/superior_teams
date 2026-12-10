import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import ".."

Rectangle {
    id: root
    required property string url
    required property string title
    required property string description
    required property string thumbnail
    required property color textColor
    required property color mutedColor
    required property color borderColor
    property string iconTone: "muted"
    signal activated(string url)
    implicitHeight: previewColumn.implicitHeight + 16
    radius: 7
    color: "#222226"
    border.color: borderColor
    ColumnLayout {
        id: previewColumn
        anchors.fill: parent
        anchors.margins: 8
        spacing: 6
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 132
            radius: 5
            color: "#17171a"
            clip: true
            Image { anchors.fill: parent; source: root.thumbnail; fillMode: Image.PreserveAspectCrop; asynchronous: true }
            Rectangle { anchors.centerIn: parent; width: 46; height: 46; radius: 23; color: "#d916161a"; FluentIcon { anchors.centerIn: parent; name: "PlayFilled"; tone: root.iconTone; iconSize: 22 } }
            TapHandler { onTapped: root.activated(root.url) }
        }
        Text { text: root.title; color: root.textColor; font.pixelSize: 13; font.weight: Font.DemiBold; wrapMode: Text.Wrap; Layout.fillWidth: true }
        Text { text: root.description; color: root.mutedColor; font.pixelSize: 11; lineHeight: 15; lineHeightMode: Text.FixedHeight; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; Layout.fillWidth: true }
        Text { text: "youtube.com  ·  Prévia simulada"; color: root.mutedColor; font.pixelSize: 10; Layout.fillWidth: true }
    }
}
