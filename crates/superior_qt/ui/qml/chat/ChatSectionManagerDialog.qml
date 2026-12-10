import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: root
    required property var theme
    required property var catalog
    required property var sectionsModel
    required property bool saving
    required property string issue
    property string sectionId: ""

    signal changeRequested(var change)

    modal: true
    parent: Overlay.overlay
    anchors.centerIn: parent
    width: 320
    padding: 14
    title: tr("chat-sections.organizeSectionDialog", "Organizar seção")
    standardButtons: Dialog.NoButton
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
    background: Rectangle {
        color: root.theme.panel
        border.color: root.theme.line
        radius: 9
    }

    function tr(key, fallback) {
        return catalog && catalog[key] ? catalog[key] : fallback
    }
    function sectionIndex() {
        for (let i = 0; i < sectionsModel.count; ++i)
            if (sectionsModel.get(i).sectionId === sectionId) return i
        return -1
    }
    function section() {
        const index = sectionIndex()
        return index < 0 ? null : sectionsModel.get(index)
    }
    function openForSection(id) {
        sectionId = id
        Qt.callLater(function() { root.open() })
    }
    function moveTo(index) {
        const current = sectionIndex()
        if (current < 0 || index < 0 || index >= sectionsModel.count) return
        const target = sectionsModel.get(index).sectionId
        if (target === sectionId) return
        close()
        changeRequested({ kind: "moveSection", sectionId: sectionId, targetId: target })
    }
    contentItem: ColumnLayout {
        spacing: 7

        Text {
            Layout.fillWidth: true
            text: root.section() ? root.section().title : ""
            color: root.theme.muted
            font.pixelSize: 11
            elide: Text.ElideRight
            bottomPadding: 5
        }

        Text {
            Layout.fillWidth: true
            visible: root.issue.length > 0
            text: root.issue
            color: root.theme.danger
            font.pixelSize: 11
            wrapMode: Text.Wrap
        }

        ChatSectionAction {
            label: root.tr("chat-sections.moveUp", "Mover para cima")
            glyph: "↑"
            textColor: root.theme.appText
            accentColor: root.theme.brand
            hoverColor: root.theme.surface2
            actionEnabled: !root.saving && root.sectionIndex() > 0
            onTriggered: root.moveTo(root.sectionIndex() - 1)
        }

        ChatSectionAction {
            label: root.tr("chat-sections.moveDown", "Mover para baixo")
            glyph: "↓"
            textColor: root.theme.appText
            accentColor: root.theme.brand
            hoverColor: root.theme.surface2
            actionEnabled: !root.saving && root.sectionIndex() >= 0 && root.sectionIndex() < root.sectionsModel.count - 1
            onTriggered: root.moveTo(root.sectionIndex() + 1)
        }

        Rectangle { Layout.fillWidth: true; height: 1; color: root.theme.line }

        ChatSectionAction {
            visible: root.section() && root.section().kind === "custom"
            label: root.tr("chat-sections.rename", "Renomear")
            textColor: root.theme.appText
            hoverColor: root.theme.surface2
            actionEnabled: !root.saving
            onTriggered: renameDialog.open()
        }

        ChatSectionAction {
            visible: root.section() && root.section().kind === "custom"
            label: root.tr("chat-sections.deleteSection", "Excluir seção")
            textColor: root.theme.danger
            hoverColor: root.theme.surface2
            actionEnabled: !root.saving
            onTriggered: deleteDialog.open()
        }

        ChatSectionAction {
            Layout.alignment: Qt.AlignRight
            Layout.fillWidth: false
            width: 70
            label: root.tr("chat-sections.close", "Fechar")
            textColor: root.theme.muted
            hoverColor: root.theme.surface2
            onTriggered: root.close()
        }
    }

    Dialog {
        id: renameDialog
        parent: Overlay.overlay
        anchors.centerIn: parent
        modal: true
        width: 340
        title: root.tr("chat-sections.renameSection", "Renomear seção")
        standardButtons: Dialog.NoButton
        background: Rectangle { color: root.theme.panel; border.color: root.theme.line; radius: 9 }
        contentItem: ColumnLayout {
            spacing: 8
            Text { text: root.tr("chat-sections.sectionName", "Nome da seção"); color: root.theme.appText; font.pixelSize: 11 }
            Rectangle {
                Layout.fillWidth: true
                height: 36
                color: root.theme.surface1
                border.color: root.theme.line
                radius: 5
                TextInput {
                    id: nameField
                    anchors.fill: parent
                    anchors.leftMargin: 10
                    anchors.rightMargin: 10
                    verticalAlignment: TextInput.AlignVCenter
                    text: root.section() ? root.section().title : ""
                    maximumLength: 50
                    selectByMouse: true
                    color: root.theme.appText
                    font.pixelSize: 12
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Item { Layout.fillWidth: true }
                ChatSectionAction {
                    Layout.fillWidth: false
                    width: 78
                    label: root.tr("chat-sections.cancel", "Cancelar")
                    textColor: root.theme.muted
                    hoverColor: root.theme.surface2
                    onTriggered: renameDialog.close()
                }
                ChatSectionAction {
                    Layout.fillWidth: false
                    width: 90
                    label: root.tr("chat-sections.saveName", "Salvar nome")
                    textColor: root.theme.appText
                    accentColor: root.theme.brand
                    hoverColor: root.theme.surface2
                    actionEnabled: nameField.text.trim().length > 0 && !root.saving
                    onTriggered: {
                        const name = nameField.text.trim()
                        const id = root.sectionId
                        renameDialog.close()
                        root.close()
                        root.changeRequested({ kind: "rename", sectionId: id, name: name })
                    }
                }
            }
        }
    }

    Dialog {
        id: deleteDialog
        parent: Overlay.overlay
        anchors.centerIn: parent
        modal: true
        width: 360
        title: root.tr("chat-sections.deleteSection", "Excluir seção")
        standardButtons: Dialog.NoButton
        background: Rectangle { color: root.theme.panel; border.color: root.theme.line; radius: 9 }
        contentItem: ColumnLayout {
            spacing: 10
            Text {
                Layout.fillWidth: true
                text: root.tr("chat-sections.sectionDeleteExplanation", "As conversas de “{name}” voltam para Conversas. O histórico será mantido.").replace("{name}", root.section() ? root.section().title : "")
                color: root.theme.muted
                font.pixelSize: 12
                wrapMode: Text.Wrap
            }
            RowLayout {
                Layout.fillWidth: true
                Item { Layout.fillWidth: true }
                ChatSectionAction {
                    Layout.fillWidth: false
                    width: 78
                    label: root.tr("chat-sections.cancel", "Cancelar")
                    textColor: root.theme.muted
                    hoverColor: root.theme.surface2
                    onTriggered: deleteDialog.close()
                }
                ChatSectionAction {
                    Layout.fillWidth: false
                    width: 90
                    label: root.tr("chat-sections.deleteSection", "Excluir seção")
                    textColor: root.theme.danger
                    hoverColor: root.theme.surface2
                    actionEnabled: !root.saving
                    onTriggered: {
                        const id = root.sectionId
                        deleteDialog.close()
                        root.close()
                        root.changeRequested({ kind: "delete", sectionId: id })
                    }
                }
            }
        }
    }
}
