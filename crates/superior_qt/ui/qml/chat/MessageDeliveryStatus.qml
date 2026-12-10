import QtQuick
import QtQuick.Controls
import ".."

Item {
    id: root

    required property string deliveryState
    property string readReceiptState: ""
    required property var catalog
    property bool dark: true
    property bool highContrast: false

    readonly property bool isRead: readReceiptState === "read" || readReceiptState === "seen"
    readonly property string statusIcon: isRead ? "EyeRegular"
        : deliveryState === "failed" ? "ErrorCircleRegular"
        : deliveryState === "scheduled" ? "CalendarClockRegular"
        : deliveryState === "pending" ? "ClockRegular"
        : deliveryState === "sent" ? "CheckmarkCircleRegular" : ""
    readonly property string statusLabel: isRead ? label("chat-screen.read", "Visualizada")
        : deliveryState === "failed" ? label("chat-screen-labels.notSent", "Não enviado")
        : deliveryState === "scheduled" ? label("chat-screen.scheduled", "Agendada")
        : deliveryState === "pending" ? label("chat-screen.sending", "Enviando…")
        : deliveryState === "sent" ? label("chat-screen.sent", "Enviada") : ""

    function label(key, fallback) {
        return catalog && catalog[key] ? catalog[key] : fallback
    }

    visible: statusIcon.length > 0
    implicitWidth: 14
    implicitHeight: 14
    width: 14
    height: 14
    Accessible.role: Accessible.Indicator
    Accessible.name: statusLabel
    ToolTip.text: statusLabel
    ToolTip.visible: statusHover.hovered && statusLabel.length > 0

    HoverHandler { id: statusHover }
    FluentIcon {
        anchors.fill: parent
        name: root.statusIcon
        tone: root.deliveryState === "failed" ? (root.highContrast ? "brand" : "danger")
            : root.isRead || root.deliveryState === "sent" || root.deliveryState === "scheduled"
                ? "brand"
                : (root.highContrast ? "brand" : root.dark ? "muted" : "light")
        iconSize: 14
    }
}
