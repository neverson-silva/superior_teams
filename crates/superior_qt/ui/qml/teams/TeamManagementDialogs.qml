import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    id: root
    anchors.fill: parent
    required property var app
    required property var theme
    required property var catalog
    required property string teamName
    required property string teamDescription
    required property string channelName
    required property bool channelArchived

    signal createTeamRequested(string name, string description, string firstChannel)
    signal createChannelRequested(string name, string description, string membershipType)
    signal updateTeamRequested(string name, string description)
    signal renameChannelRequested(string name, string description)
    signal archiveChannelRequested()
    signal deleteChannelRequested()

    function tr(key, fallback) { return root.app.tr(key, fallback) }
    function openCreateTeam() { createTeamName.text = ""; createTeamDescription.text = ""; createTeamChannel.text = "Geral"; createTeamDialog.open() }
    function openCreateChannel() { createChannelName.clear(); createChannelDescription.clear(); createChannelType.currentIndex = 0; createChannelDialog.open() }
    function openEditTeam() { editTeamName.text = root.teamName; editTeamDescription.text = root.teamDescription; editTeamDialog.open() }
    function openRenameChannel() { renameChannelName.text = root.channelName; renameChannelDescription.text = root.app.selectedTeamChannelDescription(); renameChannelDialog.open() }
    function openArchiveChannel() { archiveChannelDialog.open() }
    function openDeleteChannel() { deleteChannelDialog.open() }

    Dialog {
        id: createTeamDialog
        title: root.tr("team-sidebar.createTeam", "Criar uma equipe")
        modal: true; standardButtons: Dialog.Ok | Dialog.Cancel; anchors.centerIn: parent
        ColumnLayout {
            width: 360; spacing: 9
            Text { text: root.tr("team-sidebar.teamName", "Nome da equipe"); color: root.theme.muted; font.pixelSize: 10 }
            TextField { id: createTeamName; Layout.fillWidth: true; placeholderText: root.tr("team-sidebar.teamName", "Nome da equipe"); maximumLength: 60 }
            Text { text: root.tr("team-sidebar.description", "Descrição"); color: root.theme.muted; font.pixelSize: 10 }
            TextField { id: createTeamDescription; Layout.fillWidth: true; placeholderText: "O que esta equipe está fazendo?"; maximumLength: 120 }
            Text { text: root.tr("team-sidebar.channelName", "Primeiro canal"); color: root.theme.muted; font.pixelSize: 10 }
            TextField { id: createTeamChannel; Layout.fillWidth: true; text: "Geral"; maximumLength: 50 }
        }
        onAccepted: {
            const name = createTeamName.text.trim()
            if (name.length) root.createTeamRequested(name, createTeamDescription.text.trim(), createTeamChannel.text.trim() || "Geral")
            createTeamName.clear(); createTeamDescription.clear(); createTeamChannel.text = "Geral"
        }
    }

    Dialog {
        id: createChannelDialog
        title: root.tr("team-sidebar.newChannel", "Adicionar canal")
        modal: true; standardButtons: Dialog.Ok | Dialog.Cancel; anchors.centerIn: parent
        ColumnLayout {
            width: 350; spacing: 9
            Text { text: root.tr("team-sidebar.createChannelAria", "Criar canal em {name}").replace("{name}", root.teamName); color: root.theme.muted; font.pixelSize: 10 }
            TextField { id: createChannelName; Layout.fillWidth: true; placeholderText: root.tr("team-sidebar.channelName", "Nome do canal"); maximumLength: 50 }
            TextField { id: createChannelDescription; Layout.fillWidth: true; placeholderText: root.tr("team-sidebar.channelDescription", "Descrição (opcional)"); maximumLength: 120 }
            ComboBox {
                id: createChannelType; Layout.fillWidth: true
                model: [root.tr("team-sidebar.standardDescription", "Padrão · todos podem acessar"), root.tr("team-sidebar.privateDescription", "Privado · acesso restrito"), root.tr("team-sidebar.sharedDescription", "Compartilhado · colaboração entre equipes")]
                currentIndex: 0
                enabled: root.app.selectedTeamCan("allowCreateUpdateChannels")
                onActivated: if (currentIndex === 1 && !root.app.selectedTeamCan("allowCreatePrivateChannels")) { currentIndex = 0; root.app.conversationIssue = root.tr("team-sidebar.privateChannelNotAllowed", "A equipe não permite criar canais privados.") }
            }
        }
        onAccepted: {
            const name = createChannelName.text.trim()
            if (name.length) root.createChannelRequested(name, createChannelDescription.text.trim(), ["standard", "private", "shared"][createChannelType.currentIndex])
            createChannelName.clear(); createChannelDescription.clear(); createChannelType.currentIndex = 0
        }
    }

    Dialog {
        id: editTeamDialog
        title: root.tr("team-sidebar.rename", "Editar equipe")
        modal: true; standardButtons: Dialog.Save | Dialog.Cancel; anchors.centerIn: parent
        ColumnLayout {
            width: 350; spacing: 9
            TextField { id: editTeamName; Layout.fillWidth: true; placeholderText: root.tr("team-sidebar.teamName", "Nome da equipe"); maximumLength: 60 }
            TextField { id: editTeamDescription; Layout.fillWidth: true; placeholderText: root.tr("team-sidebar.description", "Descrição"); maximumLength: 120 }
        }
        onAccepted: if (editTeamName.text.trim().length) root.updateTeamRequested(editTeamName.text.trim(), editTeamDescription.text.trim())
    }

    Dialog {
        id: renameChannelDialog
        title: root.tr("team-sidebar.rename", "Editar canal")
        modal: true; standardButtons: Dialog.Save | Dialog.Cancel; anchors.centerIn: parent
        ColumnLayout {
            width: 350; spacing: 9
            TextField { id: renameChannelName; Layout.fillWidth: true; placeholderText: root.tr("team-sidebar.channelName", "Nome do canal"); maximumLength: 50 }
            TextField { id: renameChannelDescription; Layout.fillWidth: true; placeholderText: root.tr("team-sidebar.description", "Descrição"); maximumLength: 120 }
        }
        onAccepted: if (renameChannelName.text.trim().length) root.renameChannelRequested(renameChannelName.text.trim(), renameChannelDescription.text.trim())
    }

    Dialog {
        id: archiveChannelDialog
        title: root.channelArchived ? root.tr("team-sidebar.restoreConfirm", "Restaurar canal para permitir novas mensagens?") : root.tr("team-sidebar.archiveConfirm", "Confirmar alteração do canal")
        modal: true; standardButtons: Dialog.Yes | Dialog.Cancel; anchors.centerIn: parent
        Text {
            text: root.channelArchived
                ? root.tr("team-sidebar.restoreChannelQuestion", "Restaurar o canal para permitir novas mensagens?")
                : root.tr("team-sidebar.archiveChannelQuestion", "Arquivar o canal? As mensagens continuam disponíveis.")
            color: root.theme.appText; wrapMode: Text.Wrap; width: 330
        }
        onAccepted: root.archiveChannelRequested()
    }

    Dialog {
        id: deleteChannelDialog
        title: root.tr("team-sidebar.deleteConfirm", "Confirmar exclusão do canal")
        modal: true; standardButtons: Dialog.Yes | Dialog.Cancel; anchors.centerIn: parent
        Text {
            text: root.tr("team-sidebar.deleteChannelQuestion", "Excluir “{name}” da equipe?").replace("{name}", root.channelName)
            color: root.theme.appText; wrapMode: Text.Wrap; width: 330
        }
        onAccepted: root.deleteChannelRequested()
    }
}
