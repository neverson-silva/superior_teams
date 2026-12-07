import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: root

    required property var theme
    required property var catalog
    property string titleDraft: ""
    property string startDate: ""
    property string startTime: ""
    property string endDate: ""
    property string endTime: ""
    property string guests: ""
    property string editingTitle: ""
    property string titleOnOpen: ""
    property bool editingExistingDate: false
    property int reminderMinutes: 15
    property bool availabilityRequested: false

    signal meetingScheduled(string title, string hour, string people, int day, string date, string replaceTitle)

    title: root.catalog["schedule-meeting.create"] || "Nova reunião"
    modal: true
    anchors.centerIn: parent
    width: 470
    onOpened: {
        if (titleOnOpen.length || editingTitle.length) {
            titleDraft = titleOnOpen
            titleOnOpen = ""
        } else {
            titleDraft = ""
            guests = ""
            reminderMinutes = 15
            const start = new Date()
            start.setSeconds(0, 0)
            start.setMinutes(start.getMinutes() + (30 - start.getMinutes() % 30))
            const end = new Date(start.getTime() + 30 * 60000)
            startDate = localDate(start)
            startTime = localTime(start)
            endDate = localDate(end)
            endTime = localTime(end)
        }
        availabilityRequested = false
        titleInput.forceActiveFocus()
    }

    function pad(value) { return String(value).padStart(2, "0") }
    function localDate(date) { return date.getFullYear() + "-" + pad(date.getMonth() + 1) + "-" + pad(date.getDate()) }
    function localTime(date) { return pad(date.getHours()) + ":" + pad(date.getMinutes()) }
    function parsedStart() { return new Date(root.startDate + "T" + root.startTime + ":00") }
    function parsedEnd() { return new Date(root.endDate + "T" + root.endTime + ":00") }
    function validDate(dateText, timeText) {
        if (!/^\\d{4}-\\d{2}-\\d{2}$/.test(dateText) || !/^\\d{2}:\\d{2}$/.test(timeText)) return false
        const value = new Date(dateText + "T" + timeText + ":00")
        return !isNaN(value.getTime()) && localDate(value) === dateText && localTime(value) === timeText
    }
    function validDraft() {
        if (!titleDraft.trim() || !validDate(startDate, startTime) || !validDate(endDate, endTime)) return false
        return parsedEnd().getTime() > parsedStart().getTime() && (root.editingExistingDate || parsedStart().getTime() > Date.now())
    }
    function openForEvent(title, date, time, participants, replaceTitle) {
        titleOnOpen = title
        editingTitle = replaceTitle
        editingExistingDate = true
        startDate = date
        startTime = time
        const end = new Date(date + "T" + time + ":00")
        end.setMinutes(end.getMinutes() + 30)
        endDate = localDate(end)
        endTime = localTime(end)
        guests = participants
        reminderMinutes = 15
        open()
    }
    function openForNew() {
        editingTitle = ""
        titleOnOpen = ""
        editingExistingDate = false
        open()
    }

    contentItem: ColumnLayout {
        width: 420
        spacing: 12
        Text {
            text: root.catalog["schedule-meeting.title"] || "Título"
            color: root.theme.appText; font.pixelSize: 12; font.weight: Font.DemiBold
        }
        TextField {
            id: titleInput
            Layout.fillWidth: true
            placeholderText: root.catalog["calendar-page.eventTitlePlaceholder"]
            text: root.titleDraft
            onTextChanged: root.titleDraft = text
        }
        RowLayout {
            Layout.fillWidth: true
            Text { text: root.catalog["schedule-meeting.start"] || "Início"; color: root.theme.muted; font.pixelSize: 10; Layout.preferredWidth: 56 }
            TextField { Layout.fillWidth: true; placeholderText: root.catalog["calendar-page.scheduleDate"]; text: root.startDate; inputMask: "9999-99-99"; onTextChanged: root.startDate = text }
            TextField { Layout.preferredWidth: 82; placeholderText: "HH:MM"; text: root.startTime; inputMask: "99:99"; onTextChanged: root.startTime = text }
        }
        RowLayout {
            Layout.fillWidth: true
            Text { text: root.catalog["schedule-meeting.end"] || "Fim"; color: root.theme.muted; font.pixelSize: 10; Layout.preferredWidth: 56 }
            TextField { Layout.fillWidth: true; placeholderText: root.catalog["calendar-page.scheduleDate"]; text: root.endDate; inputMask: "9999-99-99"; onTextChanged: root.endDate = text }
            TextField { Layout.preferredWidth: 82; placeholderText: "HH:MM"; text: root.endTime; inputMask: "99:99"; onTextChanged: root.endTime = text }
        }
        RowLayout {
            Layout.fillWidth: true
            Text { text: root.catalog["schedule-meeting.reminder"] || "Lembrete"; color: root.theme.muted; font.pixelSize: 10; Layout.preferredWidth: 56 }
            ComboBox {
                Layout.fillWidth: true
                model: [
                    { value: -1, label: root.catalog["schedule-meeting.off"] || "Desativado" },
                    { value: 0, label: root.catalog["schedule-meeting.atTime"] || "No horário" },
                    { value: 5, label: "5 " + (root.catalog["schedule-meeting.before"] || "min antes") },
                    { value: 10, label: "10 " + (root.catalog["schedule-meeting.before"] || "min antes") },
                    { value: 15, label: "15 " + (root.catalog["schedule-meeting.before"] || "min antes") },
                    { value: 30, label: "30 " + (root.catalog["schedule-meeting.before"] || "min antes") },
                    { value: 60, label: "60 " + (root.catalog["schedule-meeting.before"] || "min antes") }
                ]
                textRole: "label"
                currentIndex: 4
                onActivated: function(index) { root.reminderMinutes = model[index].value }
            }
        }
        Text {
            text: root.catalog["schedule-meeting.guests"] || "Convidados (opcional)"
            color: root.theme.muted; font.pixelSize: 10
        }
        TextArea {
            Layout.fillWidth: true; Layout.preferredHeight: 62
            placeholderText: root.catalog["schedule-meeting.guestsPlaceholder"]
            text: root.guests; wrapMode: TextEdit.Wrap
            onTextChanged: root.guests = text
        }
        RowLayout {
            Layout.fillWidth: true
            Button {
                text: root.catalog["schedule-meeting.availability"] || "Ver disponibilidade"
                onClicked: root.availabilityRequested = true
            }
            Text {
                visible: root.availabilityRequested
                text: root.catalog["calendar-page.availabilityMock"]
                color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
        }
        Text {
            text: root.catalog["calendar-page.mockNotice"]
            color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true
        }
        Text {
            visible: root.titleDraft.trim().length > 0 && !root.validDraft()
            text: root.catalog["schedule-meeting.invalidNew"] || "Confira a data e os horários da reunião."
            color: root.theme.danger; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true
        }
    }

    footer: DialogButtonBox {
        alignment: Qt.AlignRight
        Button {
            text: root.catalog["schedule-meeting.cancel"] || "Cancelar"
            DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
        }
        Button {
            text: root.catalog["schedule-meeting.schedule"] || "Agendar reunião"
            highlighted: true
            enabled: root.validDraft()
            DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
        }
        onRejected: root.close()
        onAccepted: {
            const start = root.parsedStart()
            const day = (start.getDay() + 6) % 7
            const people = root.guests.trim() || "Neverson Bento · Organizador"
            const replaceTitle = root.editingTitle
            root.meetingScheduled(root.titleDraft.trim(), root.startTime, people, day, root.startDate, replaceTitle)
            root.editingTitle = ""
            root.editingExistingDate = false
            root.close()
        }
    }
}
