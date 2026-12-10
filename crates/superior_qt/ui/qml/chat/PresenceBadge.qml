import QtQuick
import QtQuick.Effects

Item {
    id: root
    required property var theme
    property string presence: "unknown"
    property real diameter: 10
    property color ringColor: theme.chatListBackground

    readonly property string normalizedState: {
        const value = String(presence || "").trim().toLocaleLowerCase().replace(/_/g, "-")
        if (["online", "available"].includes(value)) return "online"
        if (["busy", "busyidle", "in-call", "in-meeting", "inacall", "inconferencecall", "inameeting"].includes(value)) return "busy"
        if (["dnd", "donotdisturb", "urgentinterruptionsonly", "presenting", "focusing"].includes(value)) return "dnd"
        if (["away", "berightback", "be-right-back", "availableidle", "available-idle", "inactive"].includes(value)) return "away"
        if (["offline", "offwork", "appear-offline"].includes(value)) return "offline"
        if (value === "out-of-office-available") return value
        if (["outofoffice", "out-of-office"].includes(value)) return "out-of-office"
        if (["out-of-office-in-call", "outofoffice-in-call"].includes(value)) return "out-of-office-in-call"
        return "unknown"
    }
    readonly property string glyphName: {
        if (normalizedState === "online") return "PresenceAvailable16Filled"
        if (normalizedState === "busy") return "PresenceBusy16Filled"
        if (normalizedState === "away") return "PresenceAway16Filled"
        if (normalizedState === "dnd") return "PresenceDnd16Filled"
        if (normalizedState === "offline") return "PresenceOffline16Regular"
        if (normalizedState === "out-of-office-available") return "PresenceAvailable16Regular"
        if (normalizedState === "out-of-office" || normalizedState === "out-of-office-in-call") return "ArrowRightRegular"
        return ""
    }
    readonly property color glyphColor: {
        if (normalizedState === "online" || normalizedState === "out-of-office-available") return theme.chatPresenceAvailable
        if (normalizedState === "busy") return theme.chatPresenceBusy
        if (normalizedState === "away") return theme.chatPresenceAway
        if (normalizedState === "dnd") return theme.chatPresenceDnd
        if (normalizedState === "offline") return theme.muted
        return theme.chatPresenceOnAccent
    }
    readonly property color badgeColor: {
        if (normalizedState === "online" || normalizedState === "away" || normalizedState === "dnd") return theme.chatPresenceSymbolInk
        if (normalizedState === "offline") return theme.chatPresenceOfflineBadgeBackground
        if (normalizedState === "out-of-office" || normalizedState === "out-of-office-in-call") return theme.chatPresenceOofBackground
        return "transparent"
    }
    readonly property bool customBadge: normalizedState === "out-of-office" || normalizedState === "out-of-office-in-call" || normalizedState === "unknown"

    implicitWidth: diameter
    implicitHeight: diameter
    width: diameter
    height: diameter
    Accessible.ignored: true

    Rectangle {
        anchors.fill: parent
        radius: width / 2
        color: root.badgeColor
        border.width: root.customBadge ? root.theme.chatPresenceBadgeBorderWidth : 0
        border.color: root.normalizedState === "unknown" ? root.theme.chatPresenceUnknown : root.ringColor
        antialiasing: true
    }

    Image {
        id: glyph
        width: root.glyphName === "ArrowRightRegular"
            ? root.diameter * (root.diameter === 16 ? 0.875 : 0.8)
            : root.diameter
        height: width
        x: (root.width - width) / 2
        y: (root.height - height) / 2
        visible: root.glyphName.length > 0
        // MultiEffect colorization retains the source SVG luminance. The
        // library's `-light` variant is #616161, which darkens a bright target
        // color by roughly 62%. These mask assets keep the exact Fluent paths
        // while providing white pixels for luminance preserving recoloring.
        source: visible ? "../assets/fluent/" + root.glyphName + "-mask.svg" : ""
        sourceSize.width: Math.ceil(root.diameter * Screen.devicePixelRatio)
        sourceSize.height: Math.ceil(root.diameter * Screen.devicePixelRatio)
        fillMode: Image.PreserveAspectFit
        smooth: true
        asynchronous: true
        layer.enabled: visible
        layer.effect: MultiEffect {
            colorization: 1
            colorizationColor: root.glyphColor
        }
    }

    Image {
        visible: root.normalizedState === "out-of-office-in-call"
        width: Math.min(6, root.diameter * 0.6)
        height: width
        anchors.right: parent.right
        anchors.top: parent.top
        source: visible ? "../assets/fluent/CallConnectingRegular-mask.svg" : ""
        sourceSize.width: Math.ceil(width * Screen.devicePixelRatio)
        sourceSize.height: Math.ceil(height * Screen.devicePixelRatio)
        fillMode: Image.PreserveAspectFit
        layer.enabled: visible
        layer.effect: MultiEffect {
            colorization: 1
            colorizationColor: root.theme.chatPresenceOnAccent
        }
        Rectangle {
            anchors.fill: parent
            radius: width / 2
            color: root.theme.chatPresenceOofBackground
            z: -1
        }
    }
}
