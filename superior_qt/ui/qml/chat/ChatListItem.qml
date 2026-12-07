import QtQuick
import QtQuick.Controls
import ".."

Item {
    id: root
    required property var theme
    required property string chatId
    required property string title
    required property string preview
    property string typingPreview: ""
    required property string initials
    required property string tint
    required property string time
    required property string unread
    required property bool group
    required property bool muted
    required property bool meeting
    required property bool activeMeeting
    required property string presence
    required property bool draft
    required property string section
    required property string selectedChatId
    property var profileData: null
    property var openChat: function() {}
    property var openMenu: function(x, y) {}
    signal profileHoverChanged(var profile, var anchor, bool entered)

    width: ListView.view ? ListView.view.width : 320
    height: theme.chatItemHeight
    property bool selected: chatId === selectedChatId
    property bool hovered: pointer.containsMouse

    Rectangle {
        anchors.fill: parent
        radius: root.theme.chatItemRadius
        color: root.selected ? root.theme.chatItemSelectedBackground : "transparent"
        border.width: root.hovered ? 1 : 0
        border.color: root.theme.chatItemHoverBorder
        Behavior on color { ColorAnimation { duration: root.theme.chatAnimationDuration } }
    }

    Row {
        anchors.fill: parent
        anchors.leftMargin: 5
        anchors.rightMargin: 4
        spacing: root.theme.chatItemColumnGap

        Item {
            id: avatarVisual
            width: root.theme.chatAvatarSize
            height: root.theme.chatAvatarSize
            anchors.verticalCenter: parent.verticalCenter
            Rectangle {
                anchors.fill: parent
                radius: width / 2
                color: root.tint
            }
            Text {
                anchors.centerIn: parent
                text: root.initials
                color: "white"
                font.pixelSize: root.group ? 11 : 12
                font.weight: Font.DemiBold
                elide: Text.ElideRight
            }
            Rectangle {
                visible: !root.group && !root.meeting && !root.muted
                width: 10; height: 10; radius: 5
                anchors.right: parent.right; anchors.bottom: parent.bottom
                color: root.presence === "available" ? root.theme.chatPresenceAvailable
                    : root.presence === "busy" ? root.theme.chatPresenceBusy
                    : root.presence === "dnd" ? root.theme.chatPresenceDnd
                    : root.presence === "away" ? root.theme.chatPresenceAway : root.theme.chatPresenceOffline
                border.width: 2; border.color: root.theme.chatListBackground
            }
            Rectangle {
                visible: root.muted
                anchors.fill: parent; radius: width / 2
                color: root.theme.surface3
                FluentIcon { anchors.centerIn: parent; name: "AlertOffRegular"; tone: root.theme.dark ? "muted" : "light"; iconSize: 17 }
            }
            Rectangle {
                visible: root.meeting
                anchors.fill: parent; radius: width / 2
                color: root.theme.brand
                FluentIcon { anchors.centerIn: parent; name: "CalendarMonthRegular"; tone: "light"; iconSize: 16 }
            }
        }

        Column {
            anchors.verticalCenter: parent.verticalCenter
            width: Math.max(0, parent.width - root.theme.chatAvatarSize - 36 - 2 * root.theme.chatItemColumnGap)
            spacing: 2
            Text {
                width: parent.width
                height: 18
                text: root.title
                elide: Text.ElideRight
                color: root.unread.length ? root.theme.chatItemUnreadText : root.theme.chatItemPrimaryText
                font.pixelSize: 14
                font.weight: root.unread.length ? Font.DemiBold : Font.Normal
                verticalAlignment: Text.AlignVCenter
            }
            Text {
                id: messagePreview
                width: parent.width
                height: 17
                visible: root.typingPreview.length === 0
                text: root.draft && !root.preview.startsWith(qsTr("Rascunho:")) ? qsTr("Rascunho: ") + root.preview : root.preview
                elide: Text.ElideRight
                color: root.unread.length ? root.theme.chatItemUnreadText : root.theme.chatItemSecondaryText
                font.pixelSize: 13
                font.weight: root.unread.length ? Font.DemiBold : Font.Normal
                verticalAlignment: Text.AlignVCenter
            }
            Row {
                width: parent.width
                height: 17
                spacing: 5
                visible: root.typingPreview.length > 0
                Text {
                    width: parent.width - 21
                    height: parent.height
                    text: root.typingPreview
                    elide: Text.ElideRight
                    color: root.theme.meetingActiveIndicator
                    font.pixelSize: 13
                    font.weight: Font.Medium
                    verticalAlignment: Text.AlignVCenter
                }
                Row {
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 2
                    Repeater {
                        model: 3
                        delegate: Rectangle {
                            required property int index
                            width: 2.5; height: 2.5; radius: 1.25
                            anchors.verticalCenter: parent.verticalCenter
                            color: root.theme.meetingActiveIndicator
                            SequentialAnimation on opacity {
                                running: root.typingPreview.length > 0
                                loops: Animation.Infinite
                                PauseAnimation { duration: index * 115 }
                                NumberAnimation { to: 0.22; duration: 170; easing.type: Easing.InOutSine }
                                NumberAnimation { to: 1.0; duration: 170; easing.type: Easing.InOutSine }
                                PauseAnimation { duration: 460 - index * 115 }
                            }
                        }
                    }
                }
            }
        }

        Item {
            width: 36; height: 36
            anchors.verticalCenter: parent.verticalCenter
            Text {
                id: timeLabel
                anchors.right: parent.right; anchors.top: parent.top
                width: parent.width; height: 16
                text: root.time
                elide: Text.ElideLeft
                horizontalAlignment: Text.AlignRight
                color: root.unread.length ? root.theme.chatItemUnreadText : root.theme.muted
                font.pixelSize: 12
                font.weight: root.unread.length ? Font.DemiBold : Font.Medium
                visible: !root.hovered
            }
            Row {
                anchors.right: parent.right; anchors.bottom: parent.bottom
                height: 16; spacing: 6
                FluentIcon { visible: root.activeMeeting; name: "Video20Filled"; tone: "brand"; iconSize: 14; anchors.verticalCenter: parent.verticalCenter }
                Rectangle { visible: root.unread.length > 0; width: 8; height: 8; radius: 4; color: root.theme.chatItemUnreadIndicator; anchors.verticalCenter: parent.verticalCenter }
            }
            Rectangle {
                anchors.right: parent.right; anchors.top: parent.top
                width: 32; height: 32; radius: 6
                visible: root.hovered
                color: "transparent"
                FluentIcon { anchors.centerIn: parent; name: "MoreHorizontalRegular"; tone: root.theme.dark ? "muted" : "light"; iconSize: 20 }
            }
        }
    }

    MouseArea {
        id: pointer
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        property bool profileHovering: false
        function updateProfileHover() {
            const avatarPoint = avatarVisual.mapToItem(root, 0, 0)
            const insideAvatar = pointer.containsMouse && root.profileData !== null
                && !root.group && !root.meeting
                && mouseX >= avatarPoint.x && mouseX <= avatarPoint.x + avatarVisual.width
                && mouseY >= avatarPoint.y && mouseY <= avatarPoint.y + avatarVisual.height
            if (insideAvatar === profileHovering) return
            profileHovering = insideAvatar
            root.profileHoverChanged(root.profileData, avatarVisual, insideAvatar)
        }
        onEntered: updateProfileHover()
        onPositionChanged: updateProfileHover()
        onExited: {
            if (profileHovering) root.profileHoverChanged(root.profileData, avatarVisual, false)
            profileHovering = false
        }
        acceptedButtons: Qt.LeftButton | Qt.RightButton
        onClicked: function(mouse) {
            if (mouse.button === Qt.RightButton) root.openMenu(mouse.x, mouse.y)
            else if (mouse.x > width - 40) root.openMenu(width - 4, 7)
            else root.openChat()
        }
        onPressAndHold: function(mouse) { root.openMenu(mouse.x, mouse.y) }
    }
    ToolTip.visible: pointer.containsMouse
    ToolTip.text: root.title
}
