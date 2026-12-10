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
    property string joinUrl: ""
    property int selectedRecord: -1
    property var items: []
    property string transcriptText: ""
    property bool truncated: false
    property string pendingAction: ""
    property string pendingRecordId: ""

    signal requestData(string action, string joinUrl, string recordId)

    function tr(key, fallback) { return root.catalog[key] || fallback }
    function openFor(nextMode, title, meetingUrl) {
        mode = nextMode
        eventTitle = title
        joinUrl = meetingUrl || ""
        selectedRecord = -1
        items = []
        transcriptText = ""
        truncated = false
        open()
        pendingRecordId = ""
        pendingAction = nextMode === "attendance" ? "attendanceReports" : "transcripts"
        requestData(pendingAction, joinUrl, "")
    }
    function applyData(json, action) {
        let result = {}
        try { result = JSON.parse(json || "{}") } catch (error) { result = {} }
        if (action === "transcriptContent") {
            transcriptText = result.content || ""
            return
        }
        items = result.items || []
        truncated = result.truncated === true
        selectedRecord = action === "attendanceRecords" ? 0 : -1
    }
    function formatDate(value) {
        if (!value) return ""
        const date = new Date(value)
        return isNaN(date.getTime()) ? value : date.toLocaleString(Qt.locale(root.localeCode.replace("-", "_")), "ddd, d MMM · hh:mm")
    }
    function openRecords(reportId) {
        selectedRecord = 0
        items = []
        pendingAction = "attendanceRecords"
        pendingRecordId = reportId
        requestData("attendanceRecords", joinUrl, reportId)
    }

    title: mode === "attendance" ? (selectedRecord >= 0 ? tr("calendar-attendance.title", "Presença na reunião") : tr("calendar-attendance.reports", "Relatórios de presença"))
        : selectedRecord >= 0 ? tr("calendar-dialog.transcript", "Transcrição da reunião") : tr("calendar-dialog.transcripts", "Transcrições da reunião")
    modal: true
    anchors.centerIn: parent
    width: 540
    standardButtons: Dialog.Close

    contentItem: ColumnLayout {
        spacing: 10
        Text { text: root.eventTitle; color: root.theme.muted; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
        Button {
            visible: root.mode === "attendance" && root.selectedRecord >= 0 || root.mode === "transcript" && root.transcriptText.length > 0
            text: root.tr("calendar-dialog.allTranscripts", "← Voltar")
            onClicked: {
                root.selectedRecord = -1
                root.transcriptText = ""
                root.items = []
                root.pendingAction = root.mode === "attendance" ? "attendanceReports" : "transcripts"
                root.pendingRecordId = ""
                root.requestData(root.pendingAction, root.joinUrl, "")
            }
        }
        ListView {
            visible: root.mode === "transcript" && root.transcriptText.length === 0
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(300, Math.max(80, contentHeight))
            model: root.mode === "transcript" ? root.items : []
            delegate: Button {
                required property var modelData
                width: ListView.view.width
                text: root.tr("calendar-dialog.transcriptShort", "Transcrição") + " · " + root.formatDate(modelData.createdDateTime)
                onClicked: {
                    root.selectedRecord = index
                    root.pendingAction = "transcriptContent"
                    root.pendingRecordId = modelData.id
                    root.requestData("transcriptContent", root.joinUrl, modelData.id)
                }
            }
        }
        ListView {
            visible: root.mode === "attendance" && root.selectedRecord < 0
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(300, Math.max(80, contentHeight))
            model: root.mode === "attendance" ? root.items : []
            delegate: Button {
                required property var modelData
                width: ListView.view.width
                text: root.formatDate(modelData.meetingStartDateTime) + " · " + (modelData.totalParticipantCount || 0) + " " + root.tr("calendar-attendance.participants", "participantes")
                onClicked: root.openRecords(modelData.id)
            }
        }
        TextArea {
            visible: root.mode === "transcript" && root.transcriptText.length > 0
            Layout.fillWidth: true
            Layout.preferredHeight: 280
            readOnly: true
            wrapMode: TextEdit.Wrap
            color: root.theme.appText
            background: Rectangle { color: root.theme.surface0; border.color: root.theme.line; radius: 5 }
            text: root.transcriptText
        }
        ListView {
            visible: root.mode === "attendance" && root.selectedRecord >= 0
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(300, Math.max(80, contentHeight))
            model: root.mode === "attendance" && root.selectedRecord >= 0 ? root.items : []
            delegate: ItemDelegate {
                required property var modelData
                width: ListView.view.width
                text: (modelData.identity && modelData.identity.displayName || modelData.emailAddress || root.tr("calendar-attendance.participant", "Participante")) + " · " + Math.round((modelData.totalAttendanceInSeconds || 0) / 60) + " min"
            }
        }
        Text {
            visible: root.truncated
            text: root.tr("calendar-dialog.truncated", "A lista foi limitada aos primeiros resultados.")
            color: root.theme.muted; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true
        }
        Text {
            visible: root.items.length === 0 && root.transcriptText.length === 0
            text: root.mode === "attendance" ? root.tr("calendar-attendance.empty", "Nenhum relatório de presença disponível.") : root.tr("calendar-dialog.empty", "Nenhuma transcrição disponível.")
            color: root.theme.muted; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true
        }
    }
}
