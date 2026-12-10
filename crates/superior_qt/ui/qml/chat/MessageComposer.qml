import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Superior.Teams.Backend 1.0
import "../"

Item {
    id: root

    required property var app
    required property var theme
    required property var catalog
    property alias textInput: composer
    property var outgoingMentions: []
    property var mentionQuery: null
    property var mentionCandidates: []
    property int activeMentionIndex: 0
    property string trackedText: ""
    property bool assigningMention: false
    readonly property real railInset: root.parent ? root.theme.chatMessageRailInset(root.parent.width) : 0
    readonly property real avatarColumnOffset: root.parent && root.parent.width >= 384
        ? root.theme.messageAvatarSize + root.theme.chatMessageAvatarGutter : 0

    signal attachRequested()
    signal emojiRequested()
    signal moreRequested()

    Layout.fillWidth: true
    Layout.leftMargin: railInset + avatarColumnOffset
    Layout.rightMargin: railInset
    // React's composer form uses mb-2 and the chat content rail adds pb-1.
    Layout.bottomMargin: 12
    // The compact React textarea is min-h-9 (36px); the form border adds 2px.
    // Grow by the text's content height while preserving that native minimum.
    Layout.preferredHeight: (root.app.formattingOpen ? 132 : Math.max(38, Math.min(162, composer.contentHeight + 21))) + (root.app.pendingAttachmentName.length > 0 ? 30 : 0)

    function moveMentionRanges(oldText, nextText, mentions) {
        let prefix = 0
        while (prefix < oldText.length && prefix < nextText.length
                && oldText.charCodeAt(prefix) === nextText.charCodeAt(prefix)) prefix++
        let suffix = 0
        while (suffix < oldText.length - prefix && suffix < nextText.length - prefix
                && oldText.charCodeAt(oldText.length - suffix - 1)
                    === nextText.charCodeAt(nextText.length - suffix - 1)) suffix++
        const oldEnd = oldText.length - suffix
        const delta = nextText.length - oldText.length
        const movedMentions = []
        mentions.forEach(function(mention) {
            const end = mention.start + mention.length
            if (oldEnd <= mention.start) movedMentions.push(Object.assign({}, mention, { start: mention.start + delta }))
            else if (prefix >= end) movedMentions.push(mention)
        })
        return movedMentions
    }

    function refreshMentionQuery(text, caret) {
        if (!root.app.backendSelectedChatId.length || root.app.pendingAttachmentName.length) {
            root.mentionQuery = null
            root.mentionCandidates = []
            return
        }
        const match = /(^|[\s([{])@([^\s@]*)$/.exec(text.slice(0, caret))
        if (!match) {
            root.mentionQuery = null
            root.mentionCandidates = []
            root.activeMentionIndex = 0
            return
        }
        const query = match[2]
        root.mentionQuery = { start: caret - query.length - 1, end: caret, query: query,
                              chatId: root.app.backendSelectedChatId }
        let members = []
        try { members = JSON.parse(AppBackend.chatMembersJson || "[]") } catch (error) { members = [] }
        const seen = new Set()
        root.mentionCandidates = members.filter(function(member) {
            const userId = (member.userId || "").trim()
            const displayName = (member.displayName || "").trim()
            const key = userId.toLowerCase()
            if (!userId || !displayName || seen.has(key)
                    || displayName.toLocaleLowerCase().indexOf(query.toLocaleLowerCase()) < 0) return false
            seen.add(key)
            return true
        }).slice(0, 8)
        root.activeMentionIndex = 0
    }

    function handleDraftChanged() {
        if (root.assigningMention) return
        root.app.draft = composer.text
        root.outgoingMentions = moveMentionRanges(root.trackedText, composer.text, root.outgoingMentions)
        root.trackedText = composer.text
        Qt.callLater(function() { refreshMentionQuery(composer.text, composer.cursorPosition) })
    }

    function chooseMention(candidate) {
        if (!root.mentionQuery || root.mentionQuery.chatId !== root.app.backendSelectedChatId) return
        const query = root.mentionQuery
        const inserted = "@" + candidate.displayName
        const oldText = composer.text
        const nextText = oldText.slice(0, query.start) + inserted + " " + oldText.slice(query.end)
        let mentions = moveMentionRanges(oldText, nextText, root.outgoingMentions)
        mentions.push({ start: query.start, length: inserted.length, userId: candidate.userId })
        mentions.sort(function(left, right) { return left.start - right.start })
        root.assigningMention = true
        composer.text = nextText
        root.app.draft = nextText
        root.trackedText = nextText
        root.outgoingMentions = mentions
        composer.cursorPosition = query.start + inserted.length + 1
        root.assigningMention = false
        root.mentionQuery = null
        root.mentionCandidates = []
        root.activeMentionIndex = 0
        composer.forceActiveFocus()
    }

    function clearOutgoingMentions() {
        root.outgoingMentions = []
        root.mentionQuery = null
        root.mentionCandidates = []
        root.trackedText = composer.text
    }

    Connections {
        target: AppBackend
        function onChatMembersJsonChanged() {
            if (root.mentionQuery && root.mentionQuery.chatId === root.app.backendSelectedChatId)
                root.refreshMentionQuery(composer.text, composer.cursorPosition)
        }
    }

    Rectangle {
        anchors.fill: parent
        radius: 6
        color: root.theme.composerBg
        border.color: root.theme.line
        border.width: 1
        ColumnLayout {
            anchors.fill: parent
            spacing: 0
            RowLayout {
                visible: root.app.formattingOpen
                Layout.fillWidth: true; Layout.preferredHeight: 32; Layout.leftMargin: 5; Layout.rightMargin: 5; spacing: 0
                ToolButton { icon.source: "../assets/fluent/TextBoldRegular-" + (root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted; ToolTip.text: root.app.tr("message-composer.bold", "Negrito"); ToolTip.visible: hovered; onClicked: root.app.wrapComposerSelection("**", "**") }
                ToolButton { icon.source: "../assets/fluent/TextItalicRegular-" + (root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted; ToolTip.text: root.app.tr("message-composer.italic", "Itálico"); ToolTip.visible: hovered; onClicked: root.app.wrapComposerSelection("_", "_") }
                ToolButton { icon.source: "../assets/fluent/TextUnderlineRegular-" + (root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted; ToolTip.text: root.app.tr("message-composer.underline", "Sublinhado"); ToolTip.visible: hovered; onClicked: root.app.wrapComposerSelection("<u>", "</u>") }
                ToolButton { icon.source: "../assets/fluent/TextStrikethroughRegular-" + (root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted; ToolTip.text: root.app.tr("message-composer.strike", "Tachado"); ToolTip.visible: hovered; onClicked: root.app.wrapComposerSelection("~~", "~~") }
                ToolButton { icon.source: "../assets/fluent/TextBulletListRegular-" + (root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted; ToolTip.text: root.app.tr("message-composer.bulleted", "Lista com marcadores"); ToolTip.visible: hovered; onClicked: composer.insert(composer.cursorPosition, "\n• ") }
                Item { Layout.fillWidth: true }
                ToolButton { icon.source: "../assets/fluent/DeleteRegular-" + (root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted; ToolTip.text: root.app.tr("message-composer.clearDraft", "Limpar rascunho"); ToolTip.visible: hovered; onClicked: { composer.clear(); root.app.pendingAttachmentName = ""; root.app.pendingAttachmentPath = ""; root.app.pendingAttachmentKind = ""; root.app.importantDraft = false } }
            }
            Rectangle {
                visible: root.app.pendingAttachmentName.length > 0
                Layout.fillWidth: true; Layout.preferredHeight: 24; Layout.leftMargin: 9; Layout.rightMargin: 9; Layout.topMargin: 3; radius: 4; color: root.theme.surface2
                RowLayout {
                    anchors.fill: parent; anchors.leftMargin: 7; anchors.rightMargin: 3; spacing: 5
                    FluentIcon { name: "AttachRegular"; tone: "muted"; iconSize: 13 }
                    Text { text: root.app.pendingAttachmentName; color: root.theme.appText; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                    ToolButton { text: "×"; onClicked: { root.app.pendingAttachmentName = ""; root.app.pendingAttachmentPath = ""; root.app.pendingAttachmentKind = "" } }
                }
            }
            RowLayout {
                Layout.fillWidth: true; Layout.fillHeight: true; Layout.leftMargin: 0; Layout.rightMargin: 5; spacing: 0
                TextArea {
                    id: composer
                    Layout.fillWidth: true; Layout.fillHeight: true; Layout.minimumHeight: 36; Layout.maximumHeight: 160
                    placeholderText: root.app.tr("chat-screen.composerPlaceholder", "Digite uma mensagem")
                    color: root.theme.appText; placeholderTextColor: root.theme.muted
                    font.family: root.theme.chatFontFamily; font.pixelSize: 14
                    leftPadding: 10; rightPadding: 10; topPadding: 8; bottomPadding: 8
                    wrapMode: TextEdit.Wrap; background: null
                    onTextChanged: root.handleDraftChanged()
                    onCursorPositionChanged: Qt.callLater(function() { root.refreshMentionQuery(text, cursorPosition) })
                    Keys.onPressed: function(event) {
                        if (root.mentionQuery && root.mentionQuery.chatId === root.app.backendSelectedChatId) {
                            if (event.key === Qt.Key_Down && root.mentionCandidates.length) {
                                root.activeMentionIndex = (root.activeMentionIndex + 1) % root.mentionCandidates.length
                                event.accepted = true
                                return
                            }
                            if (event.key === Qt.Key_Up && root.mentionCandidates.length) {
                                root.activeMentionIndex = (root.activeMentionIndex + root.mentionCandidates.length - 1) % root.mentionCandidates.length
                                event.accepted = true
                                return
                            }
                            if (event.key === Qt.Key_Escape) {
                                root.mentionQuery = null
                                root.mentionCandidates = []
                                event.accepted = true
                                return
                            }
                            if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                                if (root.mentionCandidates.length) {
                                    root.chooseMention(root.mentionCandidates[root.activeMentionIndex])
                                    event.accepted = true
                                    return
                                }
                            }
                        }
                        if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                                && !(event.modifiers & Qt.ShiftModifier)) {
                            event.accepted = true
                            root.app.sendMessage(root.outgoingMentions)
                        }
                    }
                }
                RowLayout {
                    Layout.alignment: Qt.AlignVCenter; Layout.leftMargin: 2; spacing: 2
                    ToolButton {
                        icon.source: "../assets/fluent/TextEditStyleRegular-" + (root.app.formattingOpen ? "brand" : root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"
                        icon.width: 17; icon.height: 17; implicitWidth: 32; implicitHeight: 32; padding: 0
                        display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted
                        ToolTip.text: root.app.formattingOpen ? root.app.tr("message-composer.hideFormatting", "Ocultar formatação") : root.app.tr("message-composer.showFormatting", "Mostrar formatação")
                        ToolTip.visible: hovered
                        background: Rectangle {
                            radius: 6; color: parent.hovered ? root.theme.surface3 : "transparent"
                            Behavior on color { ColorAnimation { duration: 120 } }
                        }
                        onClicked: root.app.formattingOpen = !root.app.formattingOpen
                    }
                    ToolButton {
                        icon.source: "../assets/fluent/EmojiRegular-" + (root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"
                        icon.width: 17; icon.height: 17; implicitWidth: 32; implicitHeight: 32; padding: 0
                        display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted
                        ToolTip.text: root.app.tr("message-composer.emoji", "Emoji"); ToolTip.visible: hovered
                        background: Rectangle { radius: 6; color: parent.hovered ? root.theme.surface3 : "transparent"; Behavior on color { ColorAnimation { duration: 120 } } }
                        onClicked: root.emojiRequested()
                    }
                    ToolButton {
                        icon.source: "../assets/fluent/AttachRegular-" + (root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"
                        icon.width: 17; icon.height: 17; implicitWidth: 32; implicitHeight: 32; padding: 0
                        display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted
                        ToolTip.text: root.app.tr("message-composer.addFile", "Anexar arquivo"); ToolTip.visible: hovered
                        background: Rectangle { radius: 6; color: parent.hovered ? root.theme.surface3 : "transparent"; Behavior on color { ColorAnimation { duration: 120 } } }
                        onClicked: root.attachRequested()
                    }
                    ToolButton {
                        icon.source: "../assets/fluent/AddRegular-" + (root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"
                        icon.width: 17; icon.height: 17; implicitWidth: 32; implicitHeight: 32; padding: 0
                        display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted
                        ToolTip.text: root.app.tr("message-composer.moreOptions", "Mais opções"); ToolTip.visible: hovered
                        background: Rectangle { radius: 6; color: parent.hovered ? root.theme.surface3 : "transparent"; Behavior on color { ColorAnimation { duration: 120 } } }
                        onClicked: root.moreRequested()
                    }
                    Rectangle { Layout.preferredWidth: 1; Layout.preferredHeight: 20; Layout.leftMargin: 2; Layout.rightMargin: 2; color: root.theme.line }
                    ToolButton {
                        icon.source: "../assets/fluent/SendRegular-" + (composer.text.trim().length > 0 || root.app.pendingAttachmentName.length > 0 ? "brand" : root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"
                        icon.width: 17; icon.height: 17; implicitWidth: 32; implicitHeight: 32; padding: 0
                        display: AbstractButton.IconOnly
                        enabled: composer.text.trim().length > 0 || root.app.pendingAttachmentName.length > 0
                        palette.buttonText: enabled ? root.theme.brandBright : root.theme.muted
                        ToolTip.text: root.app.tr("message-composer.send", "Enviar mensagem"); ToolTip.visible: hovered
                        background: Rectangle { radius: 6; color: parent.hovered && parent.enabled ? root.theme.surface3 : "transparent"; Behavior on color { ColorAnimation { duration: 120 } } }
                        onClicked: root.app.sendMessage(root.outgoingMentions)
                    }
                }
            }
        }
        Rectangle {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.leftMargin: 6
            anchors.rightMargin: 6
            anchors.bottomMargin: -1
            height: 1
            radius: 1
            color: root.theme.brandBright
            visible: composer.activeFocus
            z: 2
        }
    }

    Rectangle {
        visible: root.mentionQuery !== null && root.mentionCandidates.length > 0
        x: 8
        y: -height - 7
        width: Math.min(300, Math.max(190, root.width - 16))
        height: Math.min(8, root.mentionCandidates.length) * 38 + 8
        radius: 8
        color: root.theme.surface1
        border.color: root.theme.line
        z: 50
        Column {
            anchors.fill: parent
            anchors.margins: 4
            Repeater {
                model: root.mentionCandidates
                delegate: Rectangle {
                    required property var modelData
                    required property int index
                    width: parent.width
                    height: 38
                    radius: 5
                    color: index === root.activeMentionIndex ? root.theme.surface3 : "transparent"
                    Row {
                        anchors.fill: parent
                        anchors.leftMargin: 9
                        spacing: 8
                        Rectangle {
                            anchors.verticalCenter: parent.verticalCenter
                            width: 26; height: 26; radius: 13
                            color: root.theme.brand
                            Text {
                                anchors.centerIn: parent
                                text: String(modelData.initials || modelData.displayName || "?").slice(0, 2).toUpperCase()
                                color: root.theme.appText
                                font.pixelSize: 9
                                font.weight: Font.DemiBold
                            }
                        }
                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            width: parent.width - 52
                            text: modelData.displayName
                            color: root.theme.appText
                            font.family: root.theme.chatFontFamily
                            font.pixelSize: 12
                            elide: Text.ElideRight
                        }
                    }
                    MouseArea {
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onEntered: root.activeMentionIndex = index
                        onClicked: root.chooseMention(modelData)
                    }
                }
            }
        }
    }
}
