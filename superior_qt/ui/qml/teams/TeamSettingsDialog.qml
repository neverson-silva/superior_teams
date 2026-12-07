import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Dialog {
    id: root

    required property var app
    required property var theme
    required property var catalog
    required property var teams
    required property string teamName
    required property bool archived
    property var initialSettings: ({})
    property var draftSettings: ({})
    property bool saved: false

    function tr(key, fallback) { return root.catalog[key] || fallback }
    function hasChanges() {
        const keys = ["allowCreateUpdateChannels", "allowCreatePrivateChannels", "allowDeleteChannels", "allowUserEditMessages", "allowUserDeleteMessages"]
        return keys.some((key) => root.draftSettings[key] !== root.initialSettings[key])
    }
    function updateDraft(role, value) {
        const next = Object.assign({}, root.draftSettings)
        next[role] = value
        root.draftSettings = next
        root.saved = false
    }
    function saveSettings() {
        const index = root.app.teamIndex(root.teamName)
        if (index < 0 || !root.hasChanges() || root.archived) return
        for (const key of Object.keys(root.draftSettings)) root.teams.setProperty(index, key, root.draftSettings[key])
        root.initialSettings = Object.assign({}, root.draftSettings)
        root.saved = true
    }

    title: tr("team-settings.title", "Configurações da equipe")
    modal: true
    anchors.centerIn: parent
    width: 520
    height: 520

    header: RowLayout {
        spacing: 11
        Rectangle {
            width: 34; height: 34; radius: 17; color: root.theme.brandWash
            FluentIcon { anchors.centerIn: parent; name: "OptionsRegular"; tone: "brand"; iconSize: 17 }
        }
        ColumnLayout {
            Layout.fillWidth: true; spacing: 2
            Text { text: root.title; color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
            Text { text: root.teamName; color: root.theme.muted; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
        }
        ToolButton { text: "×"; ToolTip.text: root.tr("team-settings.close", "Fechar configurações"); onClicked: root.close() }
    }

    contentItem: ColumnLayout {
        spacing: 10
        Text { text: root.tr("team-settings.description", "Estas opções alteram o que os membros podem fazer nos canais e nas mensagens desta equipe."); color: root.theme.muted; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: 3
            Repeater {
                model: [
                    { role: "allowCreateUpdateChannels", label: root.tr("team-settings.options.0.label", "Criar e editar canais"), detail: root.tr("team-settings.options.0.detail", "Membros podem criar canais e alterar suas configurações.") },
                    { role: "allowCreatePrivateChannels", label: root.tr("team-settings.options.1.label", "Criar e editar canais privados"), detail: root.tr("team-settings.options.1.detail", "Membros podem criar e alterar canais privados.") },
                    { role: "allowDeleteChannels", label: root.tr("team-settings.options.2.label", "Excluir canais"), detail: root.tr("team-settings.options.2.detail", "Membros podem excluir canais da equipe.") },
                    { role: "allowUserEditMessages", label: root.tr("team-settings.options.3.label", "Editar mensagens próprias"), detail: root.tr("team-settings.options.3.detail", "Membros podem editar as mensagens que enviaram.") },
                    { role: "allowUserDeleteMessages", label: root.tr("team-settings.options.4.label", "Excluir mensagens próprias"), detail: root.tr("team-settings.options.4.detail", "Membros podem excluir as mensagens que enviaram.") }
                ]
                delegate: Rectangle {
                    required property var modelData
                    Layout.fillWidth: true
                    implicitHeight: settingRow.implicitHeight + 14
                    radius: 5
                    color: settingHover.hovered ? root.theme.surface2 : "transparent"
                    RowLayout {
                        id: settingRow
                        anchors.fill: parent; anchors.margins: 7; spacing: 10
                        CheckBox {
                            Layout.alignment: Qt.AlignTop
                            checked: Boolean(root.draftSettings[modelData.role])
                            enabled: !root.archived
                            onToggled: root.updateDraft(modelData.role, checked)
                        }
                        ColumnLayout {
                            Layout.fillWidth: true; spacing: 2
                            Text { text: modelData.label; color: root.theme.appText; font.pixelSize: 10; font.weight: Font.DemiBold; wrapMode: Text.Wrap; Layout.fillWidth: true }
                            Text { text: modelData.detail; color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
                        }
                    }
                    HoverHandler { id: settingHover }
                }
            }
        }
        Text { visible: root.saved; text: root.tr("team-settings.saved", "Configurações salvas."); color: root.theme.good; font.pixelSize: 10; Layout.fillWidth: true }
        Text { text: root.tr("team-settings.consent", "A alteração exige consentimento administrativo do tenant."); color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
    }

    onOpened: {
        const index = root.app.teamIndex(root.teamName)
        if (index < 0) return
        const team = root.teams.get(index)
        root.initialSettings = {
            allowCreateUpdateChannels: team.allowCreateUpdateChannels,
            allowCreatePrivateChannels: team.allowCreatePrivateChannels,
            allowDeleteChannels: team.allowDeleteChannels,
            allowUserEditMessages: team.allowUserEditMessages,
            allowUserDeleteMessages: team.allowUserDeleteMessages
        }
        root.draftSettings = Object.assign({}, root.initialSettings)
        root.saved = false
    }

    footer: DialogButtonBox {
        alignment: Qt.AlignRight
        Button {
            text: root.tr("team-settings.closeButton", "Fechar")
            DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
            onClicked: root.close()
        }
        Button {
            text: root.tr("team-settings.save", "Salvar alterações")
            highlighted: true
            enabled: root.hasChanges() && !root.archived
            DialogButtonBox.buttonRole: DialogButtonBox.ActionRole
            onClicked: root.saveSettings()
        }
    }
}
