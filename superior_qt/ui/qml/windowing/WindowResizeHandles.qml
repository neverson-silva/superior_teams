import QtQuick
import QtQuick.Window

Item {
    id: root
    required property var hostWindow
    required property bool active

    readonly property int inset: 6
    anchors.fill: parent
    visible: active && hostWindow.visibility !== Window.FullScreen
    z: 1000

    MouseArea {
        anchors.left: parent.left; anchors.top: parent.top
        width: root.inset; height: root.inset
        cursorShape: Qt.SizeFDiagCursor
        onPressed: root.hostWindow.startSystemResize(Qt.TopEdge | Qt.LeftEdge)
    }
    MouseArea {
        anchors.right: parent.right; anchors.top: parent.top
        width: root.inset; height: root.inset
        cursorShape: Qt.SizeBDiagCursor
        onPressed: root.hostWindow.startSystemResize(Qt.TopEdge | Qt.RightEdge)
    }
    MouseArea {
        anchors.left: parent.left; anchors.bottom: parent.bottom
        width: root.inset; height: root.inset
        cursorShape: Qt.SizeBDiagCursor
        onPressed: root.hostWindow.startSystemResize(Qt.BottomEdge | Qt.LeftEdge)
    }
    MouseArea {
        anchors.right: parent.right; anchors.bottom: parent.bottom
        width: root.inset; height: root.inset
        cursorShape: Qt.SizeFDiagCursor
        onPressed: root.hostWindow.startSystemResize(Qt.BottomEdge | Qt.RightEdge)
    }
    MouseArea {
        anchors.left: parent.left; anchors.top: parent.top; anchors.bottom: parent.bottom
        anchors.topMargin: root.inset; anchors.bottomMargin: root.inset
        width: root.inset
        cursorShape: Qt.SizeHorCursor
        onPressed: root.hostWindow.startSystemResize(Qt.LeftEdge)
    }
    MouseArea {
        anchors.right: parent.right; anchors.top: parent.top; anchors.bottom: parent.bottom
        anchors.topMargin: root.inset; anchors.bottomMargin: root.inset
        width: root.inset
        cursorShape: Qt.SizeHorCursor
        onPressed: root.hostWindow.startSystemResize(Qt.RightEdge)
    }
    MouseArea {
        anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top
        anchors.leftMargin: root.inset; anchors.rightMargin: root.inset
        height: root.inset
        cursorShape: Qt.SizeVerCursor
        onPressed: root.hostWindow.startSystemResize(Qt.TopEdge)
    }
    MouseArea {
        anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom
        anchors.leftMargin: root.inset; anchors.rightMargin: root.inset
        height: root.inset
        cursorShape: Qt.SizeVerCursor
        onPressed: root.hostWindow.startSystemResize(Qt.BottomEdge)
    }
}
