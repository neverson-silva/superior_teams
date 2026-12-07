import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Item {
    id: root
    required property string teamName
    required property string channelName
    required property var postsModel
    required property var theme
    required property var catalog
    property bool readOnly: false
    property string authorInitials: "NB"
    property color authorTint: "#52a788"
    property var replyLabeler: function(postId) { return "" }

    signal publishRequested(string body)
    signal postMenuRequested(string postId)
    signal reactionRequested(int index)
    signal threadRequested(string postId)
    signal shareRequested(string postId)

    function tr(key, fallback, values) {
        let result = catalog && catalog[key] ? catalog[key] : fallback
        if (values) for (const name in values) result = result.split("{" + name + "}").join(String(values[name]))
        return result
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 10
        RowLayout {
            Layout.fillWidth: true
            spacing: 11
            Rectangle {
                width: 34; height: 34; radius: 17; color: root.authorTint
                Text { anchors.centerIn: parent; text: root.authorInitials; color: "white"; font.pixelSize: 9 }
            }
            TextField {
                id: composer
                enabled: !root.readOnly
                Layout.fillWidth: true
                placeholderText: root.readOnly ? root.tr("channel-conversation.archivedReadOnly", "As mensagens estão disponíveis somente para leitura.") : root.tr("channel-conversation.write", "Escrever no canal {channel}", { channel: root.channelName })
                color: root.theme.appText
                placeholderTextColor: root.theme.muted
                background: Rectangle { radius: 5; color: root.theme.appBg; border.color: root.theme.line }
                onAccepted: root.publish(composer.text)
            }
            ToolButton {
                text: "➤"
                enabled: !root.readOnly && composer.text.trim().length > 0
                palette.buttonText: root.theme.brandBright
                ToolTip.text: root.tr("channel-conversation.send", "Enviar mensagem")
                ToolTip.visible: hovered
                onClicked: root.publish(composer.text)
            }
        }
        ListView {
            id: postList
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: 10
            model: root.postsModel
            delegate: Rectangle {
                required property int index
                required property string postId
                required property string author
                required property string initials
                required property string time
                required property string body
                required property string reactions
                required property string teamName
                required property string channelName
                required property bool important
                property bool postVisible: teamName === root.teamName && channelName === root.channelName
                width: ListView.view.width
                height: postVisible ? postColumn.implicitHeight + 25 : 0
                visible: postVisible
                radius: 8
                color: root.theme.surface1
                border.color: important ? root.theme.brandBright : root.theme.line

                ColumnLayout {
                    id: postColumn
                    anchors.fill: parent
                    anchors.margins: 12
                    spacing: 8
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 9
                        Rectangle {
                            width: 32; height: 32; radius: 16; color: "#55a9c8"
                            Text { anchors.centerIn: parent; text: initials; color: "white"; font.pixelSize: 9; font.bold: true }
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 2
                            Text { text: author; color: root.theme.appText; font.pixelSize: 10; font.weight: Font.DemiBold }
                            Text { text: time; color: root.theme.muted; font.pixelSize: 8 }
                        }
                        ToolButton {
                            visible: !root.readOnly
                            text: "⋯"
                            palette.buttonText: root.theme.muted
                            ToolTip.text: root.tr("chat-screen-labels.conversationActions", "Ações da conversa")
                            ToolTip.visible: hovered
                            onClicked: root.postMenuRequested(postId)
                        }
                    }
                    Text { text: body; color: root.theme.appText; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true; textFormat: Text.PlainText }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8
                        Button { text: reactions.length ? reactions : "♡  " + root.tr("reaction.reactions.0", "Curtir"); enabled: !root.readOnly; font.pixelSize: 9; onClicked: root.reactionRequested(index) }
                        Button { text: root.replyLabeler(postId); font.pixelSize: 9; onClicked: root.threadRequested(postId) }
                        Item { Layout.fillWidth: true }
                        ToolButton {
                            text: "↗"
                            ToolTip.text: root.tr("message-actions.copyLink", "Copiar link")
                            ToolTip.visible: hovered
                            onClicked: root.shareRequested(postId)
                        }
                    }
                }
            }
        }
        Text {
            visible: root.postsModel.count === 0
            Layout.alignment: Qt.AlignHCenter
            text: root.tr("channel-conversation.empty", "Este canal ainda não tem mensagens.")
            color: root.theme.muted
            font.pixelSize: 10
        }
    }

    function publish(text) {
        const body = text.trim()
        if (body.length && !readOnly) {
            publishRequested(body)
            composer.clear()
        }
    }
}
