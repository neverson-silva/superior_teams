import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import ".."
import "ChatListProjection.js" as ChatListProjection

Item {
    id: root
    required property var theme
    required property var model
    required property var sectionsModel
    required property string selectedChat
    property string selectedChatIdOverride: ""
    property bool hasMoreData: false
    property bool sectionSaving: false
    property string sectionIssue: ""
    property var catalog: ({})
    property string emptyStateText: ""
    property var profiles: ({})
    property var customAvatars: ({})
    property string currentUserId: ""
    property string filterText: ""
    property string filterMode: "chats"
    property bool showChatPreviews: true
    property var sectionTitle: function(sectionId) { return sectionId }
    property var openChat: function(title) {}
    property var openContextMenu: function(title, x, y) {}
    property var openMentions: function() {}
    property var openSavedMessages: function() {}
    signal profileDetailsRequested(var profile, string view)
    signal loadMoreRequested()
    signal groupAvatarMembersRequested(string chatId)
    signal sectionChangeRequested(var change)
    property var collapsed: ({})
    property string draggingSection: ""
    property string dropTargetSection: ""
    // Keep section headers and chat rows in the same virtualized model so their
    // positions stay deterministic when the account catalog changes or scrolls.
    ListModel { id: displayRows }

    function displayRowFromSource(source) {
        return {
            rowKey: "chat:" + String(source.chatId || ""),
            rowKind: "chat",
            sectionFirst: false,
            chatId: String(source.chatId || ""),
            title: String(source.title || ""),
            preview: String(source.preview || ""),
            typingNames: String(source.typingNames || ""),
            profileId: String(source.profileId || ""),
            membersJson: Array.isArray(source.members) ? JSON.stringify(source.members) : String(source.membersJson || "[]"),
            hasCustomAvatar: source.hasCustomAvatar === true,
            initials: String(source.initials || ""),
            tint: String(source.tint || "#7772b4"),
            time: String(source.time || ""),
            unread: String(source.unread || ""),
            group: source.group === true,
            muted: source.muted === true,
            meeting: source.meeting === true,
            activeMeeting: source.activeMeeting === true,
            presence: String(source.presence || ""),
            draft: source.draft === true,
            section: String(source.section || "")
        }
    }

    function sectionHeaderRow(sectionIndex) {
        const sectionId = String(root.sectionsModel.get(sectionIndex).sectionId || "")
        return {
            rowKey: "section:" + sectionId,
            rowKind: "sectionHeader",
            sectionFirst: sectionIndex === 0,
            section: sectionId,
            chatId: "", title: "", preview: "", typingNames: "", profileId: "",
            initials: "", tint: "#7772b4", time: "", unread: "", group: false,
            muted: false, meeting: false, activeMeeting: false, presence: "",
            draft: false, hasCustomAvatar: false, membersJson: "[]"
        }
    }

    function syncDisplayRowValues() {
        rebuildRowsTimer.restart()
    }

    function rebuildDisplayRows() {
        const desiredRows = []
        if (!root.model || !root.sectionsModel) {
            ChatListProjection.reconcileRows(displayRows, desiredRows)
            return
        }

        const rowsBySection = new Map()
        for (let rowIndex = 0; rowIndex < root.model.count; ++rowIndex) {
            const source = root.model.get(rowIndex)
            if (!root.rowMatchesFilter(source)) continue
            if (!rowsBySection.has(source.section)) rowsBySection.set(source.section, [])
            rowsBySection.get(source.section).push(source)
        }

        for (let sectionIndex = 0; sectionIndex < root.sectionsModel.count; ++sectionIndex) {
            const sectionId = root.sectionsModel.get(sectionIndex).sectionId
            desiredRows.push(sectionHeaderRow(sectionIndex))
            if (root.collapsed[sectionId] === true) continue
            const sectionRows = rowsBySection.get(sectionId) || []
            for (let rowIndex = 0; rowIndex < sectionRows.length; ++rowIndex) {
                // ListModel roles must stay scalar; participant records travel as JSON text.
                desiredRows.push(displayRowFromSource(sectionRows[rowIndex]))
            }
        }
        ChatListProjection.reconcileRows(displayRows, desiredRows)
    }
    property var pendingProfile: null
    property var pendingProfileAnchor: null
    property var activeProfile: null

    function typingPreview(names) {
        if (!names) return ""
        const template = catalog["chat-screen.typingPreviewNames"] || "{names} estão digitando…"
        const localizedNames = String(names).replace("⟪i18n:chat-screen.unknownPerson⟫", catalog["chat-screen.unknownPerson"] || "Someone")
        return template.replace("{names}", localizedNames).replace("…", "").replace("...", "").trim()
    }

    function rowMatchesFilter(source) {
        const text = [source.title || "", source.preview || "", root.typingPreview(source.typingNames || "")]
            .join(" ").toLocaleLowerCase()
        if (!text.includes(root.filterText.trim().toLocaleLowerCase())) return false
        if (root.filterMode === "meetings") return source.meeting === true
        if (source.meeting && source.activeMeeting !== true) return false
        return root.filterMode !== "unread" || String(source.unread || "").length > 0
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

    function positionProfileCard(anchor) {
        if (!anchor || !Overlay.overlay) return
        // Match React's size, viewport margin, gap, and placement fallback order.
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
    }

    function showProfileCard() {
        if (!pendingProfile || !pendingProfileAnchor || !Overlay.overlay) return
        activeProfile = pendingProfile
        // Resolve the live anchor when the 260 ms opening delay expires.
        positionProfileCard(pendingProfileAnchor)
        profileCard.open()
    }

    function refreshProfileCardPosition() {
        if (profileCard.visible && pendingProfileAnchor) positionProfileCard(pendingProfileAnchor)
    }

    Timer { id: rebuildRowsTimer; interval: 0; onTriggered: root.rebuildDisplayRows() }
    Connections {
        target: root.model
        ignoreUnknownSignals: true
        function onCountChanged() { rebuildRowsTimer.restart() }
        function onDataChanged() { root.syncDisplayRowValues() }
        function onRowsMoved() { rebuildRowsTimer.restart() }
        function onRowsInserted() { rebuildRowsTimer.restart() }
        function onRowsRemoved() { rebuildRowsTimer.restart() }
    }
    Connections {
        target: root.sectionsModel
        ignoreUnknownSignals: true
        function onCountChanged() { rebuildRowsTimer.restart() }
        function onDataChanged() { rebuildRowsTimer.restart() }
    }
    onCollapsedChanged: rebuildRowsTimer.restart()
    onFilterTextChanged: rebuildRowsTimer.restart()
    onFilterModeChanged: rebuildRowsTimer.restart()
    Component.onCompleted: rebuildRowsTimer.start()

    Timer { id: profileOpenTimer; interval: 260; onTriggered: root.showProfileCard() }
    Timer { id: profileCloseTimer; interval: 210; onTriggered: if (!profileCard.hovered) profileCard.close() }
    Connections {
        target: list
        function onContentYChanged() { root.refreshProfileCardPosition() }
    }
    Connections {
        target: Overlay.overlay
        function onWidthChanged() { root.refreshProfileCardPosition() }
        function onHeightChanged() { root.refreshProfileCardPosition() }
    }
    readonly property string selectedChatId: {
        if (!model) return ""
        if (selectedChatIdOverride.length) {
            for (let i = 0; i < model.count; ++i)
                if (model.get(i).chatId === selectedChatIdOverride) return selectedChatIdOverride
        }
        for (let i = 0; i < model.count; ++i) {
            const item = model.get(i)
            if (item.title === selectedChat) return item.chatId
        }
        return ""
    }

    function moveSection(sourceSection, targetSection) {
        if (sourceSection === targetSection || !sectionCanMove(sourceSection)
                || !sectionCanMove(targetSection) || root.sectionSaving) return
        root.sectionChangeRequested({ kind: "moveSection", sectionId: sourceSection, targetId: targetSection })
    }

    function sectionCanMove(sectionId) {
        return sectionId !== "favorites" && sectionId !== "conversations"
            && sectionId !== "local:favorites" && sectionId !== "local:conversations"
    }

    function sectionAtContentY(contentY) {
        let cursor = root.theme.chatListViewportTopSpacing + 33 + 68
            + root.theme.chatListSectionTopSpacing + list.spacing
        for (let rowIndex = 0; rowIndex < displayRows.count; ++rowIndex) {
            const row = displayRows.get(rowIndex)
            const header = row.rowKind === "sectionHeader"
            const height = header
                ? root.theme.chatSectionHeaderHeight
                    + (row.sectionFirst ? 0 : root.theme.chatListSectionGap - root.theme.chatListRowGap)
                : root.theme.chatItemHeight
            const rowEnd = cursor + height
            if (header && contentY >= cursor && contentY <= rowEnd) {
                return { sectionId: row.section, before: contentY < cursor + height / 2 }
            }
            cursor = rowEnd + list.spacing
        }
        return null
    }

    ListView {
        id: list
        anchors.fill: parent
        clip: true
        model: displayRows
        spacing: root.theme.chatListRowGap
        boundsBehavior: Flickable.StopAtBounds
        reuseItems: true
        cacheBuffer: 480
        // Fetch the next page when the viewport reaches the end. A count change
        // can also happen because a page was appended; using it as a trigger
        // drains every page automatically when the current content is shorter
        // than the viewport and can overwhelm delegate creation.
        onAtYEndChanged: if (atYEnd && root.hasMoreData) root.loadMoreRequested()
        add: Transition {
            NumberAnimation { property: "opacity"; from: 0; to: 1; duration: root.theme.chatAnimationDuration; easing.type: Easing.OutCubic }
        }
        remove: Transition {
            NumberAnimation { property: "opacity"; to: 0; duration: root.theme.chatAnimationDuration; easing.type: Easing.OutCubic }
        }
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
        delegate: Item {
            id: sectionHeader
            required property string rowKind
            required property string section
            required property bool sectionFirst
            required property string chatId
            required property string title
            required property string preview
            required property string typingNames
            required property string profileId
            required property string membersJson
            required property bool hasCustomAvatar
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
            readonly property real sectionHeaderTopMargin: sectionFirst
                ? 0 : root.theme.chatListSectionGap - root.theme.chatListRowGap
            width: ListView.view.width
            height: rowKind === "sectionHeader"
                ? root.theme.chatSectionHeaderHeight + sectionHeaderTopMargin
                : root.theme.chatItemHeight
            opacity: rowKind === "sectionHeader" && root.draggingSection === section ? 0.55 : 1
            Behavior on opacity { NumberAnimation { duration: 120 } }
            Rectangle {
                anchors.fill: parent
                visible: sectionHeader.rowKind === "sectionHeader"
                radius: 6
                color: root.dropTargetSection === section && root.draggingSection !== section ? root.theme.brandWash : "transparent"
                Behavior on color { ColorAnimation { duration: 120 } }
                RowLayout {
                    anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top
                    height: root.theme.chatSectionHeaderHeight
                    anchors.leftMargin: 16; anchors.rightMargin: 16
                    anchors.topMargin: sectionHeader.sectionHeaderTopMargin
                    spacing: 6
                    FluentIcon {
                        name: "ChevronRightRegular"; tone: root.theme.dark ? "muted" : "light"; iconSize: 14
                        rotation: root.collapsed[sectionHeader.section] === true ? 0 : 90
                        Behavior on rotation { NumberAnimation { duration: root.theme.chatAnimationDuration; easing.type: Easing.OutCubic } }
                    }
                    Text {
                        Layout.fillWidth: true
                        text: root.sectionTitle(sectionHeader.section).toLocaleUpperCase()
                        color: root.theme.sectionHeaderText; font.pixelSize: 10; font.weight: Font.DemiBold; font.letterSpacing: 1.05
                        elide: Text.ElideRight
                    }
                }
            }
            MouseArea {
                anchors.fill: parent; hoverEnabled: true
                visible: sectionHeader.rowKind === "sectionHeader"
                cursorShape: Qt.PointingHandCursor
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                preventStealing: true
                property real pressY: 0
                property bool moved: false
                readonly property bool movable: root.sectionCanMove(sectionHeader.section)
                onPressed: function(mouse) {
                    if (mouse.button !== Qt.LeftButton || root.sectionSaving) return
                    pressY = mouse.y
                    moved = false
                    if (movable) {
                        root.draggingSection = sectionHeader.section
                        root.dropTargetSection = sectionHeader.section
                    }
                }
                onPositionChanged: function(mouse) {
                    if (!pressed || !(mouse.buttons & Qt.LeftButton) || !movable) return
                    const deltaY = mouse.y - pressY
                    if (!moved && Math.abs(deltaY) < 8) return
                    moved = true
                    const point = sectionHeader.mapToItem(list.contentItem, 0, sectionHeader.height / 2 + deltaY)
                    const target = root.sectionAtContentY(Math.max(0, point.y))
                    if (target) root.dropTargetSection = target.sectionId
                }
                onReleased: function(mouse) {
                    if (mouse.button === Qt.RightButton) {
                        if (movable) sectionManager.openForSection(sectionHeader.section)
                        return
                    }
                    if (mouse.button !== Qt.LeftButton) return
                    if (moved && movable) {
                        const deltaY = mouse.y - pressY
                        const point = sectionHeader.mapToItem(list.contentItem, 0, sectionHeader.height / 2 + deltaY)
                        const target = root.sectionAtContentY(Math.max(0, point.y))
                        if (target && target.sectionId !== sectionHeader.section) root.moveSection(sectionHeader.section, target.sectionId)
                    } else {
                        const next = Object.assign({}, root.collapsed)
                        next[sectionHeader.section] = root.collapsed[sectionHeader.section] !== true
                        root.collapsed = next
                    }
                    root.draggingSection = ""
                    root.dropTargetSection = ""
                    moved = false
                }
                onCanceled: { root.draggingSection = ""; root.dropTargetSection = ""; moved = false }
            }
            ChatListItem {
                visible: sectionHeader.rowKind === "chat"
                anchors.fill: parent
                anchors.leftMargin: 18
                anchors.rightMargin: 19
                theme: root.theme
                catalog: root.catalog
                chatId: sectionHeader.chatId
                title: sectionHeader.title
                preview: sectionHeader.preview
                typingPreview: root.typingPreview(sectionHeader.typingNames)
                showPreview: root.showChatPreviews
                profileData: root.profiles[sectionHeader.profileId] || null
                profiles: root.profiles
                currentUserId: root.currentUserId
                customAvatarSource: root.customAvatars[sectionHeader.chatId] || ""
                hasCustomAvatar: sectionHeader.hasCustomAvatar === true
                avatarMembers: {
                    try { return JSON.parse(sectionHeader.membersJson || "[]") }
                    catch (error) { return [] }
                }
                initials: sectionHeader.initials
                tint: sectionHeader.tint
                time: sectionHeader.time
                unread: sectionHeader.unread
                group: sectionHeader.group
                muted: sectionHeader.muted
                meeting: sectionHeader.meeting
                activeMeeting: sectionHeader.activeMeeting
                presence: sectionHeader.profileId && root.profiles[sectionHeader.profileId]
                    ? root.profiles[sectionHeader.profileId].presence : sectionHeader.presence
                draft: sectionHeader.draft
                section: sectionHeader.section
                selectedChatId: root.selectedChatId
                openChat: function() { root.openChat(sectionHeader.title, sectionHeader.chatId) }
                openMenu: function(x, y) {
                    const point = sectionHeader.mapToItem(list, x, y)
                    root.openContextMenu(sectionHeader.title, point.x, point.y)
                }
                onRequestGroupAvatarMembers: root.groupAvatarMembersRequested(sectionHeader.chatId)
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

    Text {
        anchors.centerIn: parent
        width: Math.max(0, parent.width - 40)
        visible: (!root.model || root.model.count === 0) && root.emptyStateText.length > 0
        text: root.emptyStateText
        color: root.theme.chatItemSecondaryText
        font.pixelSize: 12
        wrapMode: Text.Wrap
        horizontalAlignment: Text.AlignHCenter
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
        onProfileDetailsRequested: function(profile, view) { root.profileDetailsRequested(profile, view) }
    }

    ChatSectionManagerDialog {
        id: sectionManager
        theme: root.theme
        catalog: root.catalog
        sectionsModel: root.sectionsModel
        saving: root.sectionSaving
        issue: root.sectionIssue
        onChangeRequested: function(change) { root.sectionChangeRequested(change) }
    }
}
