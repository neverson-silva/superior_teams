import QtQuick
import QtQuick.Controls
import QtQuick.Window
import ".."

Item {
    id: root
    required property string sourceUrl
    required property string altText
    property int naturalWidth: 0
    property int naturalHeight: 0
    property bool gallery: false
    property var galleryItems: []
    property int galleryIndex: 0
    property color surfaceColor: "#303033"
    property color borderColor: "#45454b"
    property string iconTone: "muted"
    readonly property real aspect: naturalWidth > 0 && naturalHeight > 0 ? naturalWidth / naturalHeight : 1.6
    readonly property real maxWidth: gallery ? 128 : 320
    readonly property real maxHeight: gallery ? 112 : 240
    implicitWidth: Math.max(84, Math.min(maxWidth, maxHeight * aspect))
    implicitHeight: Math.max(84, Math.min(maxHeight, maxWidth / aspect))
    signal activated(string sourceUrl)
    function imageAt(index) {
        if (galleryItems.length) return galleryItems[index] || sourceUrl
        return sourceUrl
    }

    Rectangle {
        anchors.fill: parent
        radius: 6
        color: root.surfaceColor
        border.color: root.borderColor
        clip: true
        AnimatedImage {
            id: animatedImage
            anchors.fill: parent
            source: root.sourceUrl
            fillMode: Image.PreserveAspectFit
            playing: true
            visible: status === Image.Ready
        }
        Text {
            anchors.centerIn: parent
            width: parent.width - 16
            visible: animatedImage.status === Image.Error
            text: root.altText || "Imagem indisponível"
            color: "#b5b4bd"
            font.pixelSize: 11
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
        }
        ToolButton {
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            visible: root.sourceUrl.toLowerCase().endsWith(".gif")
            display: AbstractButton.IconOnly
            contentItem: FluentIcon { name: animatedImage.playing ? "PauseRegular" : "PlayFilled"; tone: root.iconTone; iconSize: 16 }
            ToolTip.visible: hovered
            ToolTip.text: animatedImage.playing ? "Pausar GIF" : "Reproduzir GIF"
            onClicked: animatedImage.playing = !animatedImage.playing
        }
        TapHandler { onTapped: viewer.open() }
    }
    Dialog {
        id: viewer
        parent: Overlay.overlay
        anchors.centerIn: parent
        modal: true
        width: Math.min(1000, root.Window.width * 0.9)
        height: Math.min(720, root.Window.height * 0.9)
        property int activeIndex: root.galleryIndex
        background: Rectangle { color: "#ed151518"; radius: 10; border.color: "#45454b" }
        contentItem: Item {
            Image { anchors.fill: parent; anchors.leftMargin: 64; anchors.rightMargin: 64; anchors.topMargin: 30; anchors.bottomMargin: 60; source: root.imageAt(viewer.activeIndex); fillMode: Image.PreserveAspectFit; asynchronous: true }
            ToolButton {
                anchors.left: parent.left; anchors.verticalCenter: parent.verticalCenter
                visible: root.galleryItems.length > 1
                display: AbstractButton.IconOnly
                contentItem: FluentIcon { name: "ChevronLeftRegular"; tone: root.iconTone; iconSize: 20 }
                onClicked: viewer.activeIndex = (viewer.activeIndex - 1 + root.galleryItems.length) % root.galleryItems.length
            }
            ToolButton {
                anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter
                visible: root.galleryItems.length > 1
                display: AbstractButton.IconOnly
                contentItem: FluentIcon { name: "ChevronRightRegular"; tone: root.iconTone; iconSize: 20 }
                onClicked: viewer.activeIndex = (viewer.activeIndex + 1) % root.galleryItems.length
            }
            Text { anchors.bottom: parent.bottom; anchors.horizontalCenter: parent.horizontalCenter; visible: root.galleryItems.length > 1; text: (viewer.activeIndex + 1) + " / " + root.galleryItems.length; color: "white"; font.pixelSize: 12 }
        }
        Shortcut { sequence: "Escape"; onActivated: viewer.close() }
        Shortcut { sequence: "Left"; onActivated: if (root.galleryItems.length > 1) viewer.activeIndex = (viewer.activeIndex - 1 + root.galleryItems.length) % root.galleryItems.length }
        Shortcut { sequence: "Right"; onActivated: if (root.galleryItems.length > 1) viewer.activeIndex = (viewer.activeIndex + 1) % root.galleryItems.length }
    }
}
