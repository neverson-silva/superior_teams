import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Popup {
    id: root
    required property var catalog
    required property var theme
    required property string chatTitle
    required property bool unread
    required property bool muted
    required property var sections
    property real anchorX: 0
    property real anchorY: 0

    signal openWindowRequested()
    signal markReadRequested()
    signal markUnreadRequested()
    signal muteRequested()
    signal moveToSectionRequested(string sectionId)
    signal createSectionRequested(string title)
    signal manageAppsRequested()
    signal workflowsRequested()
    signal copyLinkRequested()
    signal removeHistoryRequested()
    signal hideRequested()

    x: Math.max(8, Math.min(anchorX, parent ? parent.width - width - 8 : anchorX))
    y: Math.max(8, Math.min(anchorY, parent ? parent.height - height - 8 : anchorY))
    width: 286
    padding: 6
    modal: false
    focus: true
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
    background: Rectangle { color: root.theme.chatMenuBackground; border.color: root.theme.line; radius: 7 }

    function tr(key, fallback, values) {
        let result = catalog && catalog[key] ? catalog[key] : fallback
        if (values) for (const name in values) result = result.split("{" + name + "}").join(String(values[name]))
        return result
    }
    function actionItems() {
        return [
            { id: "openWindow", label: tr("chat-context.openWindow", "Abrir em uma nova janela"), icon: "OpenRegular" },
            { id: unread ? "markRead" : "markUnread", label: tr(unread ? "chat-context.markRead" : "chat-context.markUnread", unread ? "Marcar como lida" : "Marcar como não lida"), icon: "MailUnread20Regular" },
            { id: "moveSection", label: tr("chat-context.moveToSection", "Mover para a seção"), icon: "Star20Regular" },
            { id: muted ? "unmute" : "mute", label: tr(muted ? "chat-context.unmute" : "chat-context.mute", muted ? "Desativar mudo" : "Ativar mudo"), icon: muted ? "AlertRegular" : "AlertOffRegular" },
            { id: "manageApps", label: tr("chat-context.manageApps", "Gerenciar aplicativos"), icon: "Apps24Regular" },
            { id: "workflows", label: tr("chat-context.workflows", "Definir fluxos de trabalho"), icon: "Flow20Regular" },
            { id: "copyLink", label: tr("chat-context.copyLink", "Copiar link"), icon: "LinkRegular" },
            { id: "removeHistory", label: tr("chat-context.removeHistory", "Remover histórico de chats"), icon: "DeleteRegular", danger: true },
            { id: "hide", label: tr("chat-context.hide", "Ocultar"), icon: "EyeOff20Regular" }
        ]
    }
    function localizedSections() {
        const values = []
        for (let i = 0; i < sections.count; ++i) {
            const section = sections.get(i)
            const translatedTitle = section.kind === "favorites" ? tr("chat-sections.favorites", "Favoritos")
                : section.kind === "conversations" ? tr("chat-sections.conversations", "Conversas") : section.title
            values.push({ sectionId: section.sectionId, title: translatedTitle })
        }
        return values
    }
    function activate(actionId) {
        close()
        if (actionId === "openWindow") openWindowRequested()
        else if (actionId === "markRead") markReadRequested()
        else if (actionId === "markUnread") markUnreadRequested()
        else if (actionId === "moveSection") moveSectionDialog.open()
        else if (actionId === "mute" || actionId === "unmute") muteRequested()
        else if (actionId === "manageApps") manageAppsRequested()
        else if (actionId === "workflows") workflowsRequested()
        else if (actionId === "copyLink") copyLinkRequested()
        else if (actionId === "removeHistory") removeHistoryDialog.open()
        else if (actionId === "hide") hideRequested()
    }

    contentItem: ColumnLayout {
        spacing: 3
        Label {
            Layout.fillWidth: true
            Layout.leftMargin: 9
            Layout.rightMargin: 8
            Layout.topMargin: 5
            Layout.bottomMargin: 4
            text: root.tr("chat-context.actionsFor", "Ações para {name}", { name: root.chatTitle })
            color: root.theme.muted
            font.pixelSize: 10
            elide: Text.ElideRight
        }
        Rectangle { Layout.fillWidth: true; height: 1; color: root.theme.line }
        Repeater {
            model: root.actionItems()
            delegate: Button {
                required property var modelData
                Layout.fillWidth: true
                implicitHeight: 36
                flat: true
                onClicked: root.activate(modelData.id)
                contentItem: RowLayout {
                    spacing: 10
                    FluentIcon { name: modelData.icon; tone: modelData.danger ? "brand" : root.theme.highContrast ? "brand" : root.theme.dark ? "muted" : "light"; iconSize: 17 }
                    Text {
                        Layout.fillWidth: true
                        text: modelData.label
                        color: modelData.danger ? root.theme.danger : root.theme.appText
                        font.pixelSize: 10
                        elide: Text.ElideRight
                    }
                }
            }
        }
    }

    Dialog {
        id: moveSectionDialog
        parent: Overlay.overlay
        anchors.centerIn: parent
        modal: true
        title: root.tr("chat-context.moveToSection", "Mover para a seção")
        standardButtons: Dialog.Save | Dialog.Cancel
        ColumnLayout {
            width: 320
            spacing: 8
            ComboBox { id: sectionChoice; Layout.fillWidth: true; model: root.localizedSections(); textRole: "title"; valueRole: "sectionId" }
            Button { text: root.tr("chat-context.newSection", "Nova seção"); onClicked: newSectionDialog.open() }
        }
        onAccepted: if (sectionChoice.currentIndex >= 0) root.moveToSectionRequested(sectionChoice.currentValue)
    }

    Dialog {
        id: newSectionDialog
        parent: Overlay.overlay
        anchors.centerIn: parent
        modal: true
        title: root.tr("chat-context.newSection", "Nova seção")
        standardButtons: Dialog.Save | Dialog.Cancel
        TextField { width: 300; id: newSectionField; placeholderText: root.tr("chat-context.newSection", "Nova seção"); maximumLength: 40 }
        onAccepted: if (newSectionField.text.trim().length) root.createSectionRequested(newSectionField.text.trim())
        onClosed: newSectionField.clear()
    }

    Dialog {
        id: removeHistoryDialog
        parent: Overlay.overlay
        anchors.centerIn: parent
        modal: true
        title: root.tr("chat-context.removeHistory", "Remover histórico de chats")
        width: 390
        standardButtons: Dialog.Yes | Dialog.Cancel
        contentItem: Text {
            width: 340
            text: root.tr("chat-context.removeHistoryConfirm", "Remover o histórico de “{name}” deste chat?", { name: root.chatTitle })
            color: root.theme.appText
            wrapMode: Text.Wrap
            padding: 4
        }
        onAccepted: root.removeHistoryRequested()
    }
}
