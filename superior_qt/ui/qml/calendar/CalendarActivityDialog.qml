import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Dialog {
    id: root

    required property var theme
    required property var catalog
    required property string localeCode
    property string mode: "transcript"
    property string eventTitle: ""
    property int selectedRecord: -1

    function tr(key, fallback) { return root.catalog[key] || fallback }
    function reportTime(offset) {
        const value = new Date(Date.now() - offset * 86400000)
        return value.toLocaleString(Qt.locale(root.localeCode.replace("-", "_")), "ddd d MMM")
    }
    function transcriptContent(index) {
        if (root.localeCode.startsWith("es")) return index === 0
            ? "Neverson Bento: Empecemos con la planificación del sprint.\n\nRobert Frederico: La propuesta de arquitectura está lista para revisión.\n\nCamila Silva: Compartiré los próximos pasos en el canal."
            : "Neverson Bento: Gracias por participar.\n\nRafael Ozelin: Registraré los puntos de acción.\n\nCamila Silva: Perfecto, enviaré el resumen después de la reunión."
        if (root.localeCode.startsWith("fr")) return index === 0
            ? "Neverson Bento : Commençons par la planification du sprint.\n\nRobert Frederico : La proposition d’architecture est prête à être examinée.\n\nCamila Silva : Je partagerai les prochaines étapes dans le canal."
            : "Neverson Bento : Merci d’avoir participé.\n\nRafael Ozelin : Je noterai les actions à suivre.\n\nCamila Silva : Parfait, j’enverrai le résumé après la réunion."
        if (root.localeCode.startsWith("en")) return index === 0
            ? "Neverson Bento: Let’s start with sprint planning.\n\nRobert Frederico: The architecture proposal is ready for review.\n\nCamila Silva: I’ll share the next steps in the channel."
            : "Neverson Bento: Thanks for joining.\n\nRafael Ozelin: I’ll record the action items.\n\nCamila Silva: Perfect, I’ll send the summary after the meeting."
        return index === 0
            ? "Neverson Bento: Vamos começar pelo planejamento da sprint.\n\nRobert Frederico: A proposta de arquitetura está pronta para revisão.\n\nCamila Silva: Vou compartilhar os próximos passos no canal."
            : "Neverson Bento: Obrigado por participarem.\n\nRafael Ozelin: Vou registrar os pontos de ação.\n\nCamila Silva: Perfeito, envio o resumo depois da reunião."
    }
    function openFor(nextMode, title) {
        mode = nextMode
        eventTitle = title
        selectedRecord = -1
        open()
    }

    title: mode === "attendance" ? (selectedRecord >= 0 ? tr("calendar-attendance.title", "Presença na reunião") : tr("calendar-attendance.reports", "Relatórios de presença"))
        : mode === "participants" ? tr("calendar.eventPopover.participants", "Participantes")
        : (selectedRecord >= 0 ? tr("calendar-dialog.transcript", "Transcrição da reunião") : tr("calendar-dialog.transcripts", "Transcrições da reunião"))
    modal: true
    anchors.centerIn: parent
    width: 540
    standardButtons: Dialog.Close

    contentItem: ColumnLayout {
        spacing: 10
        Text {
            text: root.eventTitle
            color: root.theme.muted
            font.pixelSize: 10
            elide: Text.ElideRight
            Layout.fillWidth: true
        }
        Button {
            visible: root.selectedRecord >= 0
            text: root.tr("calendar-dialog.allTranscripts", "← Todas as transcrições")
            onClicked: root.selectedRecord = -1
        }
        ListView {
            visible: root.mode === "transcript" && root.selectedRecord < 0
            Layout.fillWidth: true
            Layout.preferredHeight: 132
            model: [root.tr("calendar-dialog.transcriptShort", "Transcrição") + " · " + root.reportTime(0) + " · 10:32", root.tr("calendar-dialog.transcriptShort", "Transcrição") + " · " + root.reportTime(1) + " · 10:29"]
            delegate: Button {
                required property string modelData
                width: ListView.view.width
                text: modelData
                onClicked: root.selectedRecord = index
            }
        }
        TextArea {
            visible: root.mode === "transcript" && root.selectedRecord >= 0
            Layout.fillWidth: true
            Layout.preferredHeight: 250
            readOnly: true
            wrapMode: TextEdit.Wrap
            color: root.theme.appText
            background: Rectangle { color: root.theme.surface0; border.color: root.theme.line; radius: 5 }
            text: root.transcriptContent(root.selectedRecord)
        }
        Button {
            visible: root.mode === "attendance" && root.selectedRecord >= 0
            text: root.tr("calendar-attendance.allReports", "← Todos os relatórios")
            onClicked: root.selectedRecord = -1
        }
        ListView {
            visible: root.mode === "attendance" && root.selectedRecord < 0
            Layout.fillWidth: true
            Layout.preferredHeight: 118
            model: [root.reportTime(0) + " · 10:00", root.reportTime(1) + " · 14:00"]
            delegate: Button {
                required property string modelData
                width: ListView.view.width
                text: modelData + " · 6 " + root.tr("calendar-attendance.participants", "participantes")
                onClicked: root.selectedRecord = index
            }
        }
        Text {
            visible: root.mode === "attendance" && root.selectedRecord >= 0
            text: "Neverson Bento · " + root.tr("calendar.eventPopover.organizer", "Organizador") + " · 32 min\nRobert Frederico · " + root.tr("calendar-attendance.participant", "Participante") + " · 30 min\nRafael Ozelin · " + root.tr("calendar-attendance.participant", "Participante") + " · 27 min\nCamila Silva Nunes · " + root.tr("calendar-attendance.participant", "Participante") + " · 32 min"
            color: root.theme.appText
            font.pixelSize: 11
            lineHeight: 1.7
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
        Text {
            visible: root.mode === "participants"
            text: "Neverson Bento · " + root.tr("calendar.eventPopover.organizer", "Organizador") + "\nRobert Frederico\nRafael Ozelin\nCamila Silva Nunes"
            color: root.theme.appText
            font.pixelSize: 11
            lineHeight: 1.7
            Layout.fillWidth: true
        }
        Text {
            text: root.mode === "attendance" ? root.tr("calendar-attendance.localOnly", "Dados de demonstração locais.") : root.tr("calendar-dialog.localOnly", "Conteúdo mantido apenas nesta visualização.")
            color: root.theme.muted
            font.pixelSize: 9
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
    }
}
