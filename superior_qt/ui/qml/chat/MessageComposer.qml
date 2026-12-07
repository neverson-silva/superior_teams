import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Item {
    id: root

    required property var app
    required property var theme
    required property var catalog
    property alias textInput: composer

    signal attachRequested()
    signal emojiRequested()
    signal moreRequested()

    Layout.fillWidth: true
    Layout.leftMargin: 18
    Layout.rightMargin: 18
    Layout.bottomMargin: 24
    // React's compact textarea grows from 36px to at most 160px as lines wrap.
    // Include the composer border and attachment preview in this outer height.
    Layout.preferredHeight: (root.app.formattingOpen ? 132 : Math.max(38, Math.min(162, composer.contentHeight + 26))) + (root.app.pendingAttachmentName.length > 0 ? 30 : 0)

    Rectangle {
        anchors.fill: parent
        radius: 7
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
                ToolButton { icon.source: "../assets/fluent/DeleteRegular-" + (root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: root.theme.muted; ToolTip.text: root.app.tr("message-composer.clearDraft", "Limpar rascunho"); ToolTip.visible: hovered; onClicked: { composer.clear(); root.app.pendingAttachmentName = ""; root.app.importantDraft = false } }
            }
            Rectangle {
                visible: root.app.pendingAttachmentName.length > 0
                Layout.fillWidth: true; Layout.preferredHeight: 24; Layout.leftMargin: 9; Layout.rightMargin: 9; Layout.topMargin: 3; radius: 4; color: root.theme.surface2
                RowLayout {
                    anchors.fill: parent; anchors.leftMargin: 7; anchors.rightMargin: 3; spacing: 5
                    FluentIcon { name: "AttachRegular"; tone: "muted"; iconSize: 13 }
                    Text { text: root.app.pendingAttachmentName; color: root.theme.appText; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                    ToolButton { text: "×"; onClicked: root.app.pendingAttachmentName = "" }
                }
            }
            RowLayout {
                Layout.fillWidth: true; Layout.fillHeight: true; Layout.leftMargin: 11; Layout.rightMargin: 5; spacing: 0
                TextArea {
                    id: composer
                    Layout.fillWidth: true; Layout.fillHeight: true; Layout.minimumHeight: 36; Layout.maximumHeight: 160
                    Layout.topMargin: 8; Layout.bottomMargin: 0
                    placeholderText: root.app.tr("chat-screen.composerPlaceholder", "Digite uma mensagem")
                    color: root.theme.appText; placeholderTextColor: root.theme.muted
                    font.family: root.theme.chatFontFamily; font.pixelSize: 14
                    leftPadding: 10; rightPadding: 8; topPadding: 8; bottomPadding: 8
                    wrapMode: TextEdit.Wrap; background: null
                    onTextChanged: root.app.draft = text
                    Keys.onReturnPressed: function(event) { if (!(event.modifiers & Qt.ShiftModifier)) { event.accepted = true; root.app.sendMessage() } }
                }
                RowLayout {
                    Layout.alignment: Qt.AlignBottom; Layout.leftMargin: 2; Layout.bottomMargin: 5; spacing: 0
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
                    Rectangle { Layout.preferredWidth: 1; Layout.preferredHeight: 20; Layout.leftMargin: 3; Layout.rightMargin: 3; color: root.theme.line }
                    ToolButton {
                        icon.source: "../assets/fluent/SendRegular-" + (composer.text.trim().length > 0 || root.app.pendingAttachmentName.length > 0 ? "brand" : root.theme.highContrast ? "brand" : root.app.dark ? "muted" : "light") + ".svg"
                        icon.width: 17; icon.height: 17; implicitWidth: 32; implicitHeight: 32; padding: 0
                        display: AbstractButton.IconOnly
                        enabled: composer.text.trim().length > 0 || root.app.pendingAttachmentName.length > 0
                        palette.buttonText: enabled ? root.theme.brandBright : root.theme.muted
                        ToolTip.text: root.app.tr("message-composer.send", "Enviar mensagem"); ToolTip.visible: hovered
                        background: Rectangle { radius: 6; color: parent.hovered && parent.enabled ? root.theme.surface3 : "transparent"; Behavior on color { ColorAnimation { duration: 120 } } }
                        onClicked: root.app.sendMessage()
                    }
                }
            }
        }
        Rectangle {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.leftMargin: 8
            anchors.rightMargin: 8
            anchors.bottomMargin: 1
            height: 2
            radius: 1
            color: root.theme.brandBright
            visible: composer.activeFocus
            z: 2
        }
    }
}
