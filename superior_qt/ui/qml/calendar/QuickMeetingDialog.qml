import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: root

    required property var theme
    required property var catalog
    property string titleDraft: ""
    signal startRequested(string title)

    title: root.catalog["calendar-screen.startNow"] || "Reunir agora"
    modal: true
    standardButtons: Dialog.Ok | Dialog.Cancel
    anchors.centerIn: parent
    onOpened: {
        titleDraft = root.catalog["meeting.instantTitle"] || "Reunião instantânea"
        titleInput.forceActiveFocus()
    }
    onAccepted: if (titleDraft.trim().length) startRequested(titleDraft.trim())

    contentItem: ColumnLayout {
        width: 330
        spacing: 10
        Text {
            text: root.catalog["calendar-page.quickMeetingPrompt"]
            color: root.theme.appText; wrapMode: Text.Wrap; Layout.fillWidth: true
        }
        TextField {
            id: titleInput
            Layout.fillWidth: true
            text: root.titleDraft
            onTextChanged: root.titleDraft = text
        }
    }
}
