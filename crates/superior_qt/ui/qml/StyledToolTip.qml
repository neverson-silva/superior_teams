import QtQuick
import QtQuick.Controls

ToolTip {
    id: root
    required property var theme
    property Item anchorItem: null
    property string placement: "right"
    property real anchorX: anchorItem ? anchorItem.width / 2 : 0
    property real anchorY: anchorItem ? anchorItem.height / 2 : 0
    property int maxWidth: 360

    parent: Overlay.overlay
    delay: 450
    timeout: 4000
    leftPadding: 10
    rightPadding: 10
    topPadding: 7
    bottomPadding: 7
    width: Math.min(maxWidth, Math.max(72, tooltipMetrics.advanceWidth + leftPadding + rightPadding))

    x: {
        if (!anchorItem || !Overlay.overlay) return 8
        const point = anchorItem.mapToItem(root.parent, anchorX, anchorY)
        const desired = placement === "right" ? point.x + 9 : placement === "top" ? point.x - width / 2 : point.x + 12
        return Math.max(8, Math.min(Overlay.overlay.width - width - 8, desired))
    }
    y: {
        if (!anchorItem || !Overlay.overlay) return 8
        const point = anchorItem.mapToItem(root.parent, anchorX, anchorY)
        const desired = placement === "right" ? point.y - height / 2 : point.y - height - 8
        return Math.max(8, Math.min(Overlay.overlay.height - height - 8, desired))
    }

    contentItem: Text {
        text: root.text
        color: root.theme.chatTooltipText
        font.family: root.theme.chatFontFamily
        font.pixelSize: 12
        wrapMode: Text.Wrap
        maximumLineCount: 3
        elide: Text.ElideRight
    }
    background: Rectangle {
        color: root.theme.chatTooltipBackground
        border.color: root.theme.chatTooltipBorder
        border.width: 1
        radius: 4
    }
    TextMetrics {
        id: tooltipMetrics
        text: root.text
        font.family: root.theme.chatFontFamily
        font.pixelSize: 12
    }
}
