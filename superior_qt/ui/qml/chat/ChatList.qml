import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import ".."

Item {
    id: root
    required property var theme
    required property var model
    required property var sectionsModel
    required property string selectedChat
    property var catalog: ({})
    property var profiles: ({})
    property string filterText: ""
    property string filterMode: "chats"
    property var sectionTitle: function(sectionId) { return sectionId }
    property var openChat: function(title) {}
    property var openContextMenu: function(title, x, y) {}
    property var openMentions: function() {}
    property var openSavedMessages: function() {}
    property var collapsed: ({})
    property string draggingSection: ""
    property string dropTargetSection: ""
    property var pendingProfile: null
    property var pendingProfileAnchor: null
    property var activeProfile: null

    function typingPreview(names) {
        if (!names) return ""
        const template = catalog["chat-screen.typingPreviewNames"] || "{names} estão digitando…"
        return template.replace("{names}", names).replace("…", "").replace("...", "").trim()
    }

    function requestProfileOpen(profile, anchor) {
        if (!profile || !anchor) return
        profileCloseTimer.stop()
        profileOpenTimer.stop()
        pendingProfile = profile
        pendingProfileAnchor = anchor
        profileOpenTimer.start()
    }

    function scheduleProfileClose() {
        profileOpenTimer.stop()
        if (!profileCard.hovered) profileCloseTimer.restart()
    }

    function keepProfileOpen() {
        profileCloseTimer.stop()
    }

    function showProfileCard() {
        if (!pendingProfile || !pendingProfileAnchor || !Overlay.overlay) return
        activeProfile = pendingProfile
        const anchor = pendingProfileAnchor
        const point = anchor.mapToItem(Overlay.overlay, 0, 0)
        const margin = 10, gap = 8
        profileCard.width = Math.min(340, Math.max(0, Overlay.overlay.width - margin * 2))
        profileCard.height = Math.min(447, Math.max(0, Overlay.overlay.height - margin * 2))
        const maxLeft = Overlay.overlay.width - profileCard.width - margin
        const maxTop = Overlay.overlay.height - profileCard.height - margin
        const left = Math.max(margin, Math.min(point.x + (anchor.width - profileCard.width) / 2, maxLeft))
        const below = point.y + anchor.height + gap
        const above = point.y - profileCard.height - gap
        let top = margin, x = left
        if (below <= maxTop) top = Math.max(margin, below)
        else if (above >= margin) top = Math.min(maxTop, above)
        else {
            top = Math.max(margin, Math.min(point.y + (anchor.height - profileCard.height) / 2, maxTop))
            const right = point.x + anchor.width + gap
            const leftOfAnchor = point.x - profileCard.width - gap
            if (right <= maxLeft) x = Math.max(margin, right)
            else if (leftOfAnchor >= margin) x = Math.min(maxLeft, leftOfAnchor)
        }
        profileCard.x = x
        profileCard.y = top
        profileCard.open()
    }

    readonly property string firstSection: model && model.count ? model.get(0).section : ""

    Timer { id: profileOpenTimer; interval: 260; onTriggered: root.showProfileCard() }
    Timer { id: profileCloseTimer; interval: 210; onTriggered: if (!profileCard.hovered) profileCard.close() }
    readonly property string selectedChatId: {
        if (!model) return ""
        for (let i = 0; i < model.count; ++i) {
            const item = model.get(i)
            if (item.title === selectedChat) return item.chatId
        }
        return ""
    }

    function moveSection(sourceSection, targetSection, beforeTarget) {
        if (sourceSection === targetSection || sectionKind(sourceSection) !== "custom"
                || sectionKind(targetSection) !== "custom" || !model || !model.move) return
        let sourceStart = -1, sourceCount = 0, targetStart = -1, targetCount = 0
        for (let i = 0; i < model.count; ++i) {
            const current = model.get(i).section
            if (current === sourceSection) { if (sourceStart < 0) sourceStart = i; ++sourceCount }
            if (current === targetSection) { if (targetStart < 0) targetStart = i; ++targetCount }
        }
        if (sourceStart < 0 || targetStart < 0) return
        let destination = targetStart + (beforeTarget ? 0 : targetCount)
        if (destination > sourceStart) destination -= sourceCount
        if (destination === sourceStart) return
        model.move(sourceStart, destination, sourceCount)
        let sourceSectionIndex = -1, targetSectionIndex = -1
        for (let i = 0; i < sectionsModel.count; ++i) {
            if (sectionsModel.get(i).sectionId === sourceSection) sourceSectionIndex = i
            if (sectionsModel.get(i).sectionId === targetSection) targetSectionIndex = i
        }
        if (sourceSectionIndex >= 0 && targetSectionIndex >= 0) {
            let sectionDestination = targetSectionIndex + (beforeTarget ? 0 : 1)
            if (sectionDestination > sourceSectionIndex) --sectionDestination
            if (sectionDestination !== sourceSectionIndex) sectionsModel.move(sourceSectionIndex, sectionDestination, 1)
        }
    }

    function sectionKind(sectionId) {
        for (let i = 0; i < sectionsModel.count; ++i) {
            if (sectionsModel.get(i).sectionId === sectionId) return sectionsModel.get(i).kind
        }
        return ""
    }

    function sectionAtContentY(contentY) {
        let cursor = root.theme.chatListViewportTopSpacing + 33 + 68
            + root.theme.chatListSectionTopSpacing + list.spacing
        for (let sectionIndex = 0; sectionIndex < sectionsModel.count; ++sectionIndex) {
            const sectionId = sectionsModel.get(sectionIndex).sectionId
            const headerHeight = root.theme.chatSectionHeaderHeight
                + (sectionIndex === 0 ? 0 : root.theme.chatListSectionGap - root.theme.chatListRowGap)
            const headerStart = cursor
            let rowCount = 0
            for (let rowIndex = 0; rowIndex < model.count; ++rowIndex) {
                if (model.get(rowIndex).section === sectionId) ++rowCount
            }
            const rowsExpanded = root.collapsed[sectionId] !== true
            const sectionEnd = headerStart + headerHeight + list.spacing
                + rowCount * ((rowsExpanded ? root.theme.chatItemHeight : 0) + list.spacing)
            if (contentY >= headerStart && contentY <= sectionEnd) {
                return { sectionId, before: contentY < headerStart + headerHeight / 2 }
            }
            cursor = sectionEnd
        }
        return null
    }

    ListView {
        id: list
        anchors.fill: parent
        clip: true
        model: root.model
        spacing: root.theme.chatListRowGap
        boundsBehavior: Flickable.StopAtBounds
        reuseItems: true
        cacheBuffer: 480
        section.property: "section"
        section.criteria: ViewSection.FullString
        headerPositioning: ListView.InlineHeader
        header: Column {
            width: list.width
            spacing: 0
            Item { width: 1; height: root.theme.chatListViewportTopSpacing }
            Item {
                width: list.width; height: 33
                Row {
                    anchors.left: parent.left; anchors.leftMargin: 7; anchors.top: parent.top; anchors.topMargin: 12
                    height: 14; spacing: 6
                FluentIcon { name: "ChevronDownRegular"; tone: root.theme.dark ? "muted" : "light"; iconSize: 14; anchors.verticalCenter: parent.verticalCenter }
                Text {
                    text: qsTr("EXIBIÇÕES RÁPIDAS")
                    color: root.theme.sectionHeaderText
                    font.pixelSize: 10; font.weight: Font.DemiBold; font.letterSpacing: 0.7
                    anchors.verticalCenter: parent.verticalCenter
                }
                }
            }
            Rectangle {
                width: list.width; height: 34; radius: 7
                color: mentionsHover.containsMouse ? root.theme.surface2 : "transparent"
                Row {
                    anchors.fill: parent; anchors.leftMargin: 14; spacing: 10
                    FluentIcon { name: "MentionRegular"; tone: root.theme.highContrast ? "brand" : "brand"; iconSize: 17; anchors.verticalCenter: parent.verticalCenter }
                    Text { text: qsTr("Menções"); color: root.theme.muted; font.pixelSize: 12; anchors.verticalCenter: parent.verticalCenter }
                }
                MouseArea { id: mentionsHover; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: root.openMentions() }
                Behavior on color { ColorAnimation { duration: 120 } }
            }
            Rectangle {
                width: list.width; height: 34; radius: 7
                color: savedHover.containsMouse ? root.theme.surface2 : "transparent"
                Row {
                    anchors.fill: parent; anchors.leftMargin: 14; spacing: 10
                    FluentIcon { name: "BookmarkRegular"; tone: "brand"; iconSize: 17; anchors.verticalCenter: parent.verticalCenter }
                    Text { text: qsTr("Salvo"); color: root.theme.muted; font.pixelSize: 12; anchors.verticalCenter: parent.verticalCenter }
                }
                MouseArea { id: savedHover; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: root.openSavedMessages() }
                Behavior on color { ColorAnimation { duration: 120 } }
            }
            Item { width: 1; height: root.theme.chatListSectionTopSpacing }
        }
        section.delegate: Rectangle {
            id: sectionHeader
            required property string section
            width: ListView.view.width
            height: section === root.firstSection
                ? root.theme.chatSectionHeaderHeight
                : root.theme.chatSectionHeaderHeight + root.theme.chatListSectionGap - root.theme.chatListRowGap
            color: root.dropTargetSection === section && root.draggingSection !== section ? root.theme.brandWash : "transparent"
            opacity: root.draggingSection === section ? 0.55 : 1
            radius: 6
            Behavior on color { ColorAnimation { duration: 120 } }
            Behavior on opacity { NumberAnimation { duration: 120 } }
            RowLayout {
                anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top
                height: root.theme.chatSectionHeaderHeight
                anchors.leftMargin: 16; anchors.rightMargin: 16
                anchors.topMargin: section === root.firstSection ? 0 : root.theme.chatListSectionGap - root.theme.chatListRowGap
                spacing: 6
                FluentIcon {
                    name: "ChevronRightRegular"; tone: root.theme.dark ? "muted" : "light"; iconSize: 14
                    rotation: root.collapsed[section] === true ? 0 : 90
                    Behavior on rotation { NumberAnimation { duration: root.theme.chatAnimationDuration; easing.type: Easing.OutCubic } }
                }
                Text {
                    Layout.fillWidth: true
                    text: root.sectionTitle(section).toLocaleUpperCase()
                    color: root.theme.sectionHeaderText; font.pixelSize: 10; font.weight: Font.DemiBold; font.letterSpacing: 1.05
                    elide: Text.ElideRight
                }
            }
            MouseArea {
                anchors.fill: parent; hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                acceptedButtons: Qt.LeftButton
                preventStealing: true
                property real pressY: 0
                property bool moved: false
                readonly property bool movable: root.sectionKind(section) === "custom"
                onPressed: function(mouse) {
                    pressY = mouse.y
                    moved = false
                    if (movable) {
                        root.draggingSection = section
                        root.dropTargetSection = section
                    }
                }
                onPositionChanged: function(mouse) {
                    if (!pressed || !movable) return
                    const deltaY = mouse.y - pressY
                    if (!moved && Math.abs(deltaY) < 8) return
                    moved = true
                    const point = sectionHeader.mapToItem(list.contentItem, 0, sectionHeader.height / 2 + deltaY)
                    const target = root.sectionAtContentY(Math.max(0, point.y))
                    if (target) root.dropTargetSection = target.sectionId
                }
                onReleased: function(mouse) {
                    if (moved && movable) {
                        const deltaY = mouse.y - pressY
                        const point = sectionHeader.mapToItem(list.contentItem, 0, sectionHeader.height / 2 + deltaY)
                        const target = root.sectionAtContentY(Math.max(0, point.y))
                        if (target && target.sectionId !== section) root.moveSection(section, target.sectionId, target.before)
                    } else {
                        const next = Object.assign({}, root.collapsed)
                        next[section] = root.collapsed[section] !== true
                        root.collapsed = next
                    }
                    root.draggingSection = ""
                    root.dropTargetSection = ""
                    moved = false
                }
                onCanceled: { root.draggingSection = ""; root.dropTargetSection = ""; moved = false }
            }
            ToolTip.visible: sectionHover.hovered
            ToolTip.text: root.sectionTitle(section)
            HoverHandler { id: sectionHover }
        }
        delegate: Item {
            id: row
            required property string chatId
            required property string title
            required property string preview
            required property string typingNames
            required property string profileId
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
            property bool matchesFilter: (title + " " + preview + " " + root.typingPreview(typingNames)).toLocaleLowerCase().includes(root.filterText.trim().toLocaleLowerCase())
                && (root.filterMode === "chats" || root.filterMode === "unread" && unread.length > 0 || root.filterMode === "meetings" && activeMeeting)
            height: root.collapsed[section] === true || !matchesFilter ? 0 : root.theme.chatItemHeight
            visible: height > 0
            Behavior on height { NumberAnimation { duration: root.theme.chatAnimationDuration; easing.type: Easing.OutCubic } }
            width: ListView.view.width
            ChatListItem {
                anchors.fill: parent
                anchors.leftMargin: 18
                anchors.rightMargin: 19
                theme: root.theme
                chatId: row.chatId
                title: row.title
                preview: row.preview
                typingPreview: root.typingPreview(row.typingNames)
                profileData: root.profiles[row.profileId] || null
                initials: row.initials
                tint: row.tint
                time: row.time
                unread: row.unread
                group: row.group
                muted: row.muted
                meeting: row.meeting
                activeMeeting: row.activeMeeting
                presence: row.presence
                draft: row.draft
                section: row.section
                selectedChatId: root.selectedChatId
                openChat: function() { root.openChat(row.title) }
                openMenu: function(x, y) {
                    const point = row.mapToItem(list, x, y)
                    root.openContextMenu(row.title, point.x, point.y)
                }
                onProfileHoverChanged: function(profile, anchor, entered) {
                    if (entered) root.requestProfileOpen(profile, anchor)
                    else root.scheduleProfileClose()
                }
            }
        }
        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded; width: 5 }
        move: Transition { NumberAnimation { properties: "x,y"; duration: 190; easing.type: Easing.OutCubic } }
        moveDisplaced: Transition { NumberAnimation { properties: "x,y"; duration: 190; easing.type: Easing.OutCubic } }
    }

    ChatProfileHoverCard {
        id: profileCard
        parent: Overlay.overlay
        theme: root.theme
        catalog: root.catalog
        profile: root.activeProfile
        onHoveredChanged: if (hovered) root.keepProfileOpen(); else root.scheduleProfileClose()
        onConversationRequested: function(chatTitle) {
            close()
            root.openChat(chatTitle)
        }
    }
}
