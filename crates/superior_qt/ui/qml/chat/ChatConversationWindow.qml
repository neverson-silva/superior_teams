import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Window
import ".."
import "ChatListMockData.js" as ChatListMockData

Window {
    id: root
    required property var theme
    required property var catalog
    required property string chatId
    required property string chatTitle
    required property string initials
    required property string tint
    required property bool group
    required property var initialMessages
    required property var initialSharedFiles
    required property var initialApps

    property string selectedTab: "chat"
    property bool formattingOpen: false
    property string pendingAttachmentName: ""
    property bool importantDraft: false
    property string draft: ""
    property string conversationIssue: ""
    property var activeUserProfile: null
    property string activeUserProfileView: "overview"
    property bool dark: theme.dark
    property var muted: theme.muted
    signal messagesChanged(string title, var snapshot, var addedMessage)
    signal closedForChat(string id)
    signal openChatRequested(string chatTitle)

    width: 840
    height: 680
    minimumWidth: 500
    minimumHeight: 360
    visible: false
    title: chatTitle
    color: theme.surface1
    palette.window: theme.surface1
    palette.windowText: theme.appText
    palette.base: theme.surface1
    palette.text: theme.appText
    palette.button: theme.surface2
    palette.buttonText: theme.appText
    palette.highlight: theme.brand
    palette.highlightedText: theme.textOnAccent

    function tr(key, fallback) {
        return catalog && catalog[key] ? catalog[key] : fallback
    }

    function openMentionProfile(userId, displayName) {
        activeUserProfile = ChatListMockData.profileFor(userId, displayName)
        activeUserProfileView = "overview"
        userProfileDialog.open()
    }

    function snapshotMessages() {
        const result = []
        for (let i = 0; i < conversationMessages.count; ++i) result.push(conversationMessages.get(i))
        return result
    }

    function navigateToQuotedMessage(messageId) {
        const targetId = String(messageId || "").trim()
        for (let index = 0; index < conversationMessages.count; index++) {
            if (String(conversationMessages.get(index).messageId || "") !== targetId) continue
            messageList.positionViewAtIndex(index, ListView.Center)
            conversationIssue = ""
            return
        }
        conversationIssue = "A mensagem citada não está disponível nesta janela."
    }

    function appendMessage(message, notifyMain) {
        conversationMessages.append(message)
        messageList.positionViewAtBeginning()
        if (notifyMain !== false) messagesChanged(chatTitle, snapshotMessages(), message)
    }

    function sendMessage() {
        let body = messageComposer.textInput.text.trim()
        if (!body.length && !pendingAttachmentName.length) return
        if (!body.length) body = "Arquivo compartilhado: " + pendingAttachmentName
        const message = {
            author: "Neverson Bento", initials: "NB", tint: "#52a788",
            time: Qt.formatTime(new Date(), "hh:mm"), date: Qt.formatDate(new Date(), "yyyy-MM-dd"),
            body: body, contentJson: pendingAttachmentName.length ? JSON.stringify({ blocks: [], attachments: [{ name: pendingAttachmentName, contentType: "application/octet-stream" }] }) : "", mine: true, reaction: "", hasAttachment: pendingAttachmentName.length > 0,
            important: importantDraft, deliveryState: "sent"
        }
        appendMessage(message, true)
        draft = ""
        pendingAttachmentName = ""
        importantDraft = false
        messageComposer.textInput.clear()
    }

    function wrapComposerSelection(openMarker, closeMarker) {
        const editor = messageComposer.textInput
        const start = editor.selectionStart
        const end = editor.selectionEnd
        const selected = editor.selectedText || "texto"
        editor.remove(start, end)
        editor.insert(start, openMarker + selected + closeMarker)
        editor.select(start + openMarker.length, start + openMarker.length + selected.length)
    }

    onClosing: closedForChat(chatId)

    ListModel {
        id: conversationMessages
        Component.onCompleted: {
            for (let i = 0; i < root.initialMessages.length; ++i) append(root.initialMessages[i])
        }
    }
    ListModel {
        id: sharedFiles
        Component.onCompleted: {
            for (let i = 0; i < root.initialSharedFiles.length; ++i) append(root.initialSharedFiles[i])
        }
    }
    ListModel {
        id: appItems
        Component.onCompleted: {
            for (let i = 0; i < root.initialApps.length; ++i) append(root.initialApps[i])
        }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 60
            color: root.theme.surface1
            border.color: root.theme.line
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 14
                anchors.rightMargin: 12
                spacing: 10

                Rectangle {
                    width: 38; height: 38; radius: 19; color: root.tint
                    Text { anchors.centerIn: parent; text: root.initials; color: "white"; font.pixelSize: 12; font.weight: Font.DemiBold }
                }
                Text {
                    text: root.chatTitle
                    color: root.theme.appText
                    font.pixelSize: 16
                    font.weight: Font.DemiBold
                    elide: Text.ElideRight
                    Layout.maximumWidth: 320
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignVCenter
                }
                RowLayout {
                    spacing: 2
                    Repeater {
                        model: [
                            { key: "chat", label: root.tr("chat-list.chat", "Chat") },
                            { key: "shared", label: root.tr("chat-list.shared", "Compartilhado") },
                            { key: "apps", label: root.tr("chat-list.apps", "Apps") }
                        ]
                        delegate: Item {
                            required property var modelData
                            width: tabLabel.implicitWidth + 18
                            Layout.fillHeight: true
                            Text {
                                id: tabLabel
                                anchors.centerIn: parent
                                text: modelData.label
                                color: root.selectedTab === modelData.key ? root.theme.appText : root.theme.muted
                                font.pixelSize: 12
                                font.weight: Font.Medium
                            }
                            Rectangle {
                                anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom
                                anchors.leftMargin: 4; anchors.rightMargin: 4
                                height: 3; radius: 1
                                color: root.selectedTab === modelData.key ? root.theme.brand : "transparent"
                            }
                            MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.selectedTab = modelData.key }
                        }
                    }
                }
                Item { Layout.fillWidth: true }
                FluentIcon { name: "PersonAddRegular"; tone: root.theme.dark ? "muted" : "light"; iconSize: 17; ToolTip.text: root.tr("chat-list.participants", "Participantes"); ToolTip.visible: participantHover.hovered; HoverHandler { id: participantHover } }
                FluentIcon { name: "SearchRegular"; tone: root.theme.dark ? "muted" : "light"; iconSize: 17; ToolTip.text: root.tr("chat-list.searchConversation", "Buscar nesta conversa"); ToolTip.visible: searchHover.hovered; HoverHandler { id: searchHover } }
            }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: root.selectedTab === "chat"
            ListView {
                id: messageList
                anchors.fill: parent
                anchors.leftMargin: root.theme.chatMessageRailInset(parent.width)
                anchors.rightMargin: root.theme.chatMessageRailInset(parent.width)
                anchors.topMargin: 20
                anchors.bottomMargin: 8
                spacing: 11
                clip: true
                model: conversationMessages
                verticalLayoutDirection: ListView.BottomToTop
                boundsBehavior: Flickable.StopAtBounds
                reuseItems: true
                delegate: Item {
                    id: messageDelegate
                    required property string author
                    required property string messageId
                    required property string initials
                    required property string tint
                    required property string time
                    required property string body
                    required property string contentJson
                    required property bool mine
                    required property string reaction
                    required property bool hasAttachment
                    required property bool important
                    width: messageList.width
                    height: bubble.implicitHeight + (hasAttachment ? 42 : 0) + 23
                    RowLayout {
                        anchors.fill: parent
                        spacing: 9
                        layoutDirection: mine ? Qt.RightToLeft : Qt.LeftToRight
                        Rectangle {
                            visible: !mine
                            Layout.alignment: Qt.AlignTop
                            width: 30; height: 30; radius: 15; color: tint
                            Text { anchors.centerIn: parent; text: initials; color: "white"; font.pixelSize: 9; font.weight: Font.DemiBold }
                        }
                        ColumnLayout {
                            Layout.minimumWidth: 0
                            Layout.maximumWidth: Math.min(messageList.width * .84, 800)
                            spacing: 3
                            RowLayout {
                                visible: !mine
                                spacing: 8
                                Text { text: author; color: root.theme.chatMessageSender; font.pixelSize: 10; font.weight: Font.DemiBold }
                                Text { text: time; color: root.theme.muted; font.pixelSize: 9 }
                            }
                            Rectangle {
                                id: bubble
                                Layout.minimumWidth: 0
                                Layout.maximumWidth: parent.Layout.maximumWidth
                                implicitWidth: Math.min(Math.max(contentView.implicitWidth + 30, hasAttachment ? 230 : 0), messageList.width * .84, 800)
                                implicitHeight: contentView.implicitHeight + 18
                                radius: 6
                                color: mine ? root.theme.messageOutgoing : root.theme.messageIncoming
                                border.color: important ? root.theme.warningBorder : "transparent"
                                MessageContentView {
                                    id: contentView
                                    anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top
                                    anchors.leftMargin: root.theme.chatMessageInlinePadding; anchors.rightMargin: root.theme.chatMessageInlinePadding; anchors.topMargin: 9
                                    width: parent.width - root.theme.chatMessageInlinePadding * 2
                                    contentJson: messageDelegate.contentJson
                                    fallbackText: messageDelegate.body
                                    messageChatId: root.chatId
                                    messageId: messageDelegate.messageId
                                    catalog: root.catalog
                                    outgoing: messageDelegate.mine
                                    textColor: messageDelegate.mine ? root.theme.messageOutgoingText : root.theme.messageIncomingText
                                    mutedColor: root.theme.muted
                                    surfaceColor: root.theme.surface3
                                    borderColor: root.theme.line
                                    quoteAccentColor: root.theme.messageQuoteAccent
                                    quoteBackgroundColor: root.theme.messageQuoteBackground
                                    quoteBorderColor: root.theme.messageQuoteBorder
                                    quoteMaxWidth: root.theme.messageQuoteMaxWidth
                                    fontFamily: root.theme.chatFontFamily
                                    iconTone: root.theme.dark ? "muted" : "light"
                                    onLinkActivated: function(url) { if (!Qt.openUrlExternally(url)) root.conversationIssue = "Não foi possível abrir: " + url }
                                    onProfileRequested: function(userId, displayName) { root.openMentionProfile(userId, displayName) }
                                    onAttachmentAction: function(action, name) { root.conversationIssue = (action === "download" ? "Download simulado: " : "Copiado: ") + name }
                                    onQuoteActivated: function(messageId) { root.navigateToQuotedMessage(messageId) }
                                }
                            }
                            Text { visible: reaction.length > 0; text: reaction; color: root.theme.muted; font.pixelSize: 10; leftPadding: 7; topPadding: 2 }
                            MessageDeliveryStatus {
                                visible: mine
                                Layout.alignment: Qt.AlignRight
                                deliveryState: String(conversationMessages.get(messageDelegate.index).deliveryState || "sent")
                                readReceiptState: String(conversationMessages.get(messageDelegate.index).readReceiptState || "")
                                catalog: root.catalog
                                dark: root.theme.dark
                            }
                        }
                        Item { Layout.fillWidth: true }
                    }
                }
            }
        }

        ColumnLayout {
            visible: root.selectedTab === "shared"
            Layout.fillWidth: true; Layout.fillHeight: true
            Layout.margins: 16
            spacing: 8
            Text { text: root.tr("shared-files.label", "Arquivos compartilhados nesta conversa"); color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
            ListView {
                Layout.fillWidth: true; Layout.fillHeight: true; clip: true; model: sharedFiles; spacing: 2
                delegate: Rectangle {
                    required property string fileName
                    required property string sender
                    required property string date
                    required property string category
                    width: ListView.view.width; height: 54; radius: 6; color: "transparent"
                    RowLayout {
                        anchors.fill: parent; anchors.leftMargin: 10; anchors.rightMargin: 8; spacing: 10
                        FluentIcon { name: category === "Imagem" ? "ImageAddRegular" : "DocumentRegular"; tone: root.theme.dark ? "muted" : "light"; iconSize: 17 }
                        ColumnLayout {
                            Layout.fillWidth: true; spacing: 2
                            Text { text: fileName; color: root.theme.appText; font.pixelSize: 11; elide: Text.ElideRight; Layout.fillWidth: true }
                            Text { text: sender + " · " + date + " · " + category; color: root.theme.muted; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                        }
                    }
                }
            }
        }

        ColumnLayout {
            visible: root.selectedTab === "apps"
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.margins: 16; spacing: 10
            Text { text: root.tr("chat-tabs.section", "Apps e guias da conversa"); color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
            Repeater {
                model: appItems
                delegate: Rectangle {
                    required property string appName
                    required property string appType
                    Layout.fillWidth: true; Layout.preferredHeight: 62; radius: 8; color: root.theme.surface1; border.color: root.theme.line
                    RowLayout {
                        anchors.fill: parent; anchors.leftMargin: 12; spacing: 10
                        FluentIcon { name: "WindowHeaderHorizontalRegular"; tone: "brand"; iconSize: 20 }
                        ColumnLayout {
                            Layout.fillWidth: true; spacing: 3
                            Text { text: appName; color: root.theme.appText; font.pixelSize: 11; font.weight: Font.DemiBold }
                            Text { text: appType; color: root.theme.muted; font.pixelSize: 9 }
                        }
                    }
                }
            }
            Text { visible: appItems.count === 0; text: root.tr("chat-tabs.emptyTitle", "Nenhum app ou guia foi encontrado"); color: root.theme.muted; font.pixelSize: 11; Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 35 }
            Item { Layout.fillHeight: true }
        }

        MessageComposer {
            id: messageComposer
            app: root
            theme: root.theme
            catalog: root.catalog
            onAttachRequested: attachmentMenu.open()
            onEmojiRequested: emojiPopup.open()
        }
    }

    Menu {
        id: attachmentMenu
        MenuItem { text: root.tr("message-composer.file", "Arquivo"); onTriggered: root.pendingAttachmentName = "Anexo de demonstração.txt" }
        MenuItem { text: root.tr("message-composer.image", "Imagem"); onTriggered: root.pendingAttachmentName = "Imagem de demonstração.png" }
    }
    Popup {
        id: emojiPopup
        x: 20; y: root.height - 210; width: 250; height: 100; padding: 8
        background: Rectangle { color: root.theme.chatMenuBackground; radius: 8; border.color: root.theme.line }
        Row {
            anchors.centerIn: parent; spacing: 4
            Repeater {
                model: ["😀", "😂", "😍", "👍", "🎉", "😮"]
                delegate: ToolButton {
                    required property string modelData
                    text: modelData; font.pixelSize: 20
                    onClicked: { messageComposer.textInput.insert(messageComposer.textInput.cursorPosition, modelData); emojiPopup.close() }
                }
            }
        }
    }
    UserProfileDialog {
        id: userProfileDialog
        theme: root.theme
        catalog: root.catalog
        profile: root.activeUserProfile
        initialView: root.activeUserProfileView
        onClosed: root.activeUserProfile = null
        onConversationRequested: function(chatTitle) {
            root.activeUserProfile = null
            root.openChatRequested(chatTitle)
        }
    }
}
