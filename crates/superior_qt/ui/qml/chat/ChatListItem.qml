import QtQuick
import ".."
import "ChatAvatarModel.js" as AvatarModel

Item {
    id: root
    required property var theme
    property var catalog: ({})
    required property string chatId
    required property string title
    required property string preview
    property bool showPreview: true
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
    property var profiles: ({})
    property string currentUserId: ""
    readonly property bool selfChat: chatId === "48:notes"
    readonly property string normalizedCurrentUserId: String(currentUserId || "")
        .replace(/^8:orgid:/i, "").trim().toLowerCase()
    readonly property var resolvedProfileData: {
        if (selfChat) {
            const currentProfile = profiles[normalizedCurrentUserId]
            if (currentProfile) return currentProfile
            const profileIds = Object.keys(profiles || ({}))
            for (let index = 0; index < profileIds.length; index++) {
                const candidate = profiles[profileIds[index]]
                const candidateId = String(candidate && candidate.id || profileIds[index])
                    .replace(/^8:orgid:/i, "").trim().toLowerCase()
                if (candidateId === normalizedCurrentUserId) return candidate
            }
        }
        return profileData
    }
    property string customAvatarSource: ""
    property bool hasCustomAvatar: false
    signal requestGroupAvatarMembers()
    property var avatarMembers: []
    property string requestedRosterForChatId: ""
    readonly property var displayedGroupMembers: {
        const members = AvatarModel.nonSelfMembers(avatarMembers, currentUserId, 4)
        return Array.isArray(members) ? members : []
    }
    property var openChat: function() {}
    property var openMenu: function(x, y) {}
    signal profileHoverChanged(var profile, var anchor, bool entered)

    width: ListView.view ? ListView.view.width : 320
    height: theme.chatItemHeight
    property bool selected: chatId === selectedChatId
    property bool hovered: pointer.containsMouse

    function localizedPreview(value) {
        return String(value || "").replace(/⟪i18n:([^⟫]+)⟫/g, function(token, descriptor) {
            const parts = descriptor.split("|")
            const key = parts[0]
            let translated = String(root.catalog[key] || token)
            if (parts.length > 1 && parts[1].startsWith("count=")) {
                const count = Number(parts[1].slice(6))
                const plural = translated.match(/\{count, plural, one \{([^}]*)\} other \{([^}]*)\}\}/)
                if (plural) translated = (count === 1 ? plural[1] : plural[2]).replace(/#/g, String(count))
            }
            return translated
        })
    }

    // Match React's lazy ConversationAvatar: visible group rows hydrate an
    // absent roster, participant photos, and a configured chat photo. All are
    // persisted by the Qt backend in this account's own cache.
    function requestAvatarRosterIfNeeded() {
        const members = Array.isArray(root.displayedGroupMembers) ? root.displayedGroupMembers : []
        const profiles = root.profiles || ({})
        const memberPhotosMissing = members.some(function(member) {
            const userId = String(member && member.userId || "").replace(/^8:orgid:/i, "").toLowerCase()
            return !profiles[userId] || !profiles[userId].photo
        })
        const rosterMissing = members.length === 0
        const customPhotoMissing = root.hasCustomAvatar && !root.customAvatarSource
        if (!root.group || root.meeting || !root.chatId
            || (!rosterMissing && !memberPhotosMissing && !customPhotoMissing)
            || root.requestedRosterForChatId === root.chatId) return
        root.requestedRosterForChatId = root.chatId
        root.requestGroupAvatarMembers()
    }

    Component.onCompleted: requestAvatarRosterIfNeeded()
    onChatIdChanged: requestAvatarRosterIfNeeded()
    onGroupChanged: requestAvatarRosterIfNeeded()
    onAvatarMembersChanged: requestAvatarRosterIfNeeded()
    onProfilesChanged: requestAvatarRosterIfNeeded()
    onHasCustomAvatarChanged: requestAvatarRosterIfNeeded()
    onCustomAvatarSourceChanged: requestAvatarRosterIfNeeded()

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
                antialiasing: true
            }
            Item {
                id: groupAvatar
                anchors.fill: parent
                visible: root.group && !root.meeting && !root.muted && !root.hasCustomAvatar && root.displayedGroupMembers.length > 0
                clip: true
                layer.enabled: visible
                layer.smooth: true
                layer.textureSize: Qt.size(Math.ceil(width * Screen.devicePixelRatio), Math.ceil(height * Screen.devicePixelRatio))
                layer.samplerName: "source"
                layer.effect: CircularAvatarEffect {}
                Rectangle {
                    anchors.fill: parent
                    radius: width / 2
                    color: root.theme.stroke
                    antialiasing: true
                }
                Repeater {
                    model: root.displayedGroupMembers.length
                    delegate: Item {
                        required property int index
                        readonly property var person: root.displayedGroupMembers[index] || ({})
                        readonly property var profile: root.profiles[String(person.userId || "").replace(/^8:orgid:/i, "").toLowerCase()] || ({})
                        readonly property int memberCount: root.displayedGroupMembers.length
                        readonly property bool horizontalRow: memberCount <= 3
                        width: horizontalRow ? (groupAvatar.width - memberCount + 1) / memberCount : (groupAvatar.width - 1) / 2
                        height: horizontalRow ? groupAvatar.height : (groupAvatar.height - 1) / 2
                        x: horizontalRow ? index * (width + 1) : (index % 2) * (width + 1)
                        y: horizontalRow ? 0 : Math.floor(index / 2) * (height + 1)
                        Rectangle {
                            anchors.fill: parent
                            color: root.theme.surface3
                            Text {
                                anchors.centerIn: parent
                                text: {
                                    const words = String(person.displayName || "").trim().split(/\s+/).filter(Boolean)
                                    if (!words.length) return "?"
                                    if (words.length === 1) return words[0].slice(0, 2).toUpperCase()
                                    return (words[0][0] + words[words.length - 1][0]).toUpperCase()
                                }
                                color: root.theme.chatItemPrimaryText
                                font.pixelSize: 9
                                font.weight: Font.DemiBold
                                visible: !photo.visible || photo.status !== Image.Ready
                            }
                        }
                        Image {
                            id: photo
                            anchors.fill: parent
                            source: profile.photo || ""
                            visible: !!profile.photo
                            asynchronous: true
                            smooth: true
                            mipmap: true
                            fillMode: Image.PreserveAspectCrop
                            sourceSize.width: Math.max(Math.ceil(width * Screen.devicePixelRatio), Math.ceil(96 * Screen.devicePixelRatio))
                            sourceSize.height: Math.max(Math.ceil(height * Screen.devicePixelRatio), Math.ceil(96 * Screen.devicePixelRatio))
                        }
                    }
                }
            }
            Image {
                id: customChatAvatar
                anchors.fill: parent
                source: root.customAvatarSource
                visible: root.group && !root.meeting && !root.muted && !!root.customAvatarSource
                asynchronous: true
                smooth: true
                mipmap: true
                fillMode: Image.PreserveAspectCrop
                sourceSize.width: Math.max(Math.ceil(width * Screen.devicePixelRatio), Math.ceil(96 * Screen.devicePixelRatio))
                sourceSize.height: Math.max(Math.ceil(height * Screen.devicePixelRatio), Math.ceil(96 * Screen.devicePixelRatio))
                layer.enabled: visible
                layer.smooth: true
                layer.textureSize: Qt.size(Math.ceil(width * Screen.devicePixelRatio), Math.ceil(height * Screen.devicePixelRatio))
                layer.samplerName: "source"
                layer.effect: CircularAvatarEffect {}
            }
            Text {
                visible: (root.group && !groupAvatar.visible
                          && (!customChatAvatar.visible || customChatAvatar.status !== Image.Ready))
                         || (!root.group && (!root.resolvedProfileData || !root.resolvedProfileData.photo
                                             || avatarPhoto.status !== Image.Ready))
                anchors.centerIn: parent
                text: root.selfChat && root.resolvedProfileData && root.resolvedProfileData.initials
                      ? String(root.resolvedProfileData.initials) : root.initials
                color: "white"
                font.pixelSize: root.group ? 11 : 12
                font.weight: Font.DemiBold
                elide: Text.ElideRight
            }
            Image {
                id: avatarPhoto
                anchors.fill: parent
                visible: !root.group && !root.muted && !root.meeting
                         && !!root.resolvedProfileData && !!root.resolvedProfileData.photo
                source: visible ? Qt.resolvedUrl(root.resolvedProfileData.photo) : ""
                sourceSize.width: Math.max(Math.ceil(width * Screen.devicePixelRatio), Math.ceil(96 * Screen.devicePixelRatio))
                sourceSize.height: Math.max(Math.ceil(height * Screen.devicePixelRatio), Math.ceil(96 * Screen.devicePixelRatio))
                fillMode: Image.PreserveAspectCrop
                asynchronous: true
                smooth: true
                mipmap: true
                layer.enabled: visible
                layer.smooth: true
                layer.textureSize: Qt.size(Math.ceil(width * Screen.devicePixelRatio), Math.ceil(height * Screen.devicePixelRatio))
                layer.samplerName: "source"
                layer.effect: CircularAvatarEffect {}
            }
            Rectangle {
                visible: !root.group && !root.meeting && !root.muted
                width: root.theme.chatPresenceAvatarBadgeSize
                height: root.theme.chatPresenceAvatarBadgeSize
                anchors.right: parent.right; anchors.bottom: parent.bottom
                color: "transparent"
                PresenceBadge {
                    anchors.fill: parent
                    theme: root.theme
                    presence: root.resolvedProfileData && root.resolvedProfileData.presence
                        && root.resolvedProfileData.presence !== "unknown"
                        ? root.resolvedProfileData.presence : root.presence
                    diameter: root.theme.chatPresenceAvatarBadgeSize
                    ringColor: root.theme.surface1
                }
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
                text: root.localizedPreview(root.title)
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
                         && root.showPreview && root.preview.trim().length > 0
                text: root.draft && !root.preview.startsWith(qsTr("Rascunho:")) ? qsTr("Rascunho: ") + root.localizedPreview(root.preview) : root.localizedPreview(root.preview)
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
                    color: root.theme.chatTypingIndicator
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
                            color: root.theme.chatTypingIndicator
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
            const insideAvatar = pointer.containsMouse && root.resolvedProfileData !== null
                && !root.group && !root.meeting
                && mouseX >= avatarPoint.x && mouseX <= avatarPoint.x + avatarVisual.width
                && mouseY >= avatarPoint.y && mouseY <= avatarPoint.y + avatarVisual.height
            if (insideAvatar === profileHovering) return
            profileHovering = insideAvatar
            root.profileHoverChanged(root.resolvedProfileData, avatarVisual, insideAvatar)
        }
        onEntered: updateProfileHover()
        onPositionChanged: updateProfileHover()
        onExited: {
            if (profileHovering) root.profileHoverChanged(root.resolvedProfileData, avatarVisual, false)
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
    StyledToolTip {
        id: titleTooltip
        theme: root.theme
        anchorItem: pointer
        placement: "cursor"
        anchorX: pointer.mouseX
        anchorY: pointer.mouseY
        text: root.title
        visible: pointer.containsMouse && !pointer.profileHovering && root.title.length > 0
        delay: 550
    }

}
