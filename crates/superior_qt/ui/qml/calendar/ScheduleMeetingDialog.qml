import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: root

    required property var theme
    required property var catalog
    property string localeCode: "pt-BR"
    property string titleDraft: ""
    property string startDate: ""
    property string startTime: ""
    property string endDate: ""
    property string endTime: ""
    property string guests: ""
    property string editingTitle: ""
    property string editingEventId: ""
    property string transactionId: ""
    property string titleOnOpen: ""
    property string accountNow: ""
    property bool editingExistingDate: false
    property bool allDay: false
    property int reminderMinutes: 15
    property bool saving: false
    property string saveIssue: ""

    signal meetingScheduled(string title, string hour, string people, int day, string date, string replaceTitle, string startsAt, string endsAt, int reminder, string replaceEventId, string transactionId, bool allDay)
    signal availabilityRequested(string addressesJson, string startsAt, string endsAt)
    property var availabilityData: ({})

    title: root.catalog["schedule-meeting.create"] || "Nova reunião"
    modal: true
    anchors.centerIn: parent
    width: 470
    closePolicy: saving ? Popup.NoAutoClose : Popup.CloseOnEscape | Popup.CloseOnPressOutside
    onOpened: {
        saving = false
        saveIssue = ""
        if (!editingEventId.length && !transactionId.length)
            transactionId = Qt.createUuid().replace(/[{}]/g, "")
        if (titleOnOpen.length || editingTitle.length) {
            titleDraft = titleOnOpen
            titleOnOpen = ""
        } else {
            titleDraft = ""
            guests = ""
            reminderMinutes = 15
            const start = root.accountNow.length ? new Date(root.accountNow + "Z") : new Date()
            start.setUTCSeconds(0, 0)
            start.setUTCMinutes(start.getUTCMinutes() + (30 - start.getUTCMinutes() % 30))
            const end = new Date(start.getTime() + 30 * 60000)
            startDate = localDate(start)
            startTime = localTime(start)
            endDate = localDate(end)
            endTime = localTime(end)
        }
        titleInput.forceActiveFocus()
    }

    function pad(value) { return String(value).padStart(2, "0") }
    function localDate(date) { return date.getUTCFullYear() + "-" + pad(date.getUTCMonth() + 1) + "-" + pad(date.getUTCDate()) }
    function localTime(date) { return pad(date.getUTCHours()) + ":" + pad(date.getUTCMinutes()) }
    function parsedStart() { return new Date(root.startDate + "T" + (root.allDay ? "00:00" : root.startTime) + ":00Z") }
    function parsedEnd() { return new Date(root.endDate + "T" + (root.allDay ? "00:00" : root.endTime) + ":00Z") }
    function validDateKey(dateText) {
        if (!/^\d{4}-\d{2}-\d{2}$/.test(dateText)) return false
        const value = new Date(dateText + "T00:00:00Z")
        return !isNaN(value.getTime()) && localDate(value) === dateText
    }
    function validDate(dateText, timeText) {
        if (!/^\d{4}-\d{2}-\d{2}$/.test(dateText) || !/^\d{2}:\d{2}$/.test(timeText)) return false
        const value = new Date(dateText + "T" + timeText + ":00Z")
        return !isNaN(value.getTime()) && localDate(value) === dateText && localTime(value) === timeText
    }
    function validDraft() {
        if (!titleDraft.trim()) return false
        if (root.allDay ? (!validDateKey(startDate) || !validDateKey(endDate)) : (!validDate(startDate, startTime) || !validDate(endDate, endTime))) return false
        const now = root.accountNow.length ? new Date(root.accountNow + "Z") : new Date()
        return root.endDate > root.startDate && parsedEnd().getTime() > parsedStart().getTime()
            && (root.editingExistingDate || parsedStart().getTime() > now.getTime())
            && (root.editingEventId.length > 0 || root.validGuestList())
    }
    function guestAddresses() {
        const seen = new Set()
        return root.guests.split(/[;,\n]+/).map(value => value.trim()).filter(value => {
            if (!value) return false
            const normalized = value.toLowerCase()
            if (seen.has(normalized)) return false
            seen.add(normalized)
            return true
        })
    }
    function validGuestList() {
        const addresses = root.guestAddresses()
        return addresses.length <= 100 && addresses.every(value => value.length <= 254
            && /^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(value))
    }
    function reminderOptions() {
        const values = [-1, 0, 5, 10, 15, 30, 60]
        if (root.reminderMinutes >= 0 && values.indexOf(root.reminderMinutes) < 0)
            values.push(root.reminderMinutes)
        values.sort((a, b) => a - b)
        return values.map(value => ({
            value: value,
            label: value < 0 ? (root.catalog["schedule-meeting.off"] || "Desativado")
                : value === 0 ? (root.catalog["schedule-meeting.atTime"] || "No horário")
                : value + " " + (root.catalog["schedule-meeting.before"] || "min antes")
        }))
    }
    function openForEvent(title, date, time, accountEndDateTime, participants, replaceTitle, durationMinutes, reminderBeforeStart, replaceEventId, eventIsAllDay) {
        titleOnOpen = title
        editingTitle = replaceTitle
        editingEventId = replaceEventId || ""
        transactionId = editingEventId.length ? "" : Qt.createUuid().replace(/[{}]/g, "")
        editingExistingDate = true
        allDay = eventIsAllDay === true
        startDate = date
        startTime = allDay ? "00:00" : time
        if (accountEndDateTime && accountEndDateTime.length >= 16) {
            endDate = accountEndDateTime.slice(0, 10)
            endTime = allDay ? "00:00" : accountEndDateTime.slice(11, 16)
        } else {
            const end = new Date(date + "T" + time + ":00Z")
            end.setUTCMinutes(end.getUTCMinutes() + Math.max(1, Number(durationMinutes) || 30))
            endDate = localDate(end)
            endTime = localTime(end)
        }
        guests = participants
        reminderMinutes = reminderBeforeStart === undefined || reminderBeforeStart === null ? 15 : Number(reminderBeforeStart)
        open()
    }
    function openForNew() {
        editingTitle = ""
        editingEventId = ""
        transactionId = Qt.createUuid().replace(/[{}]/g, "")
        titleOnOpen = ""
        editingExistingDate = false
        allDay = false
        open()
    }

    contentItem: ColumnLayout {
        width: 420
        spacing: 12
        enabled: !root.saving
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
            TextField { visible: !root.allDay; Layout.preferredWidth: 82; placeholderText: "HH:MM"; text: root.startTime; inputMask: "99:99"; onTextChanged: root.startTime = text }
        }
        RowLayout {
            Layout.fillWidth: true
            Text { text: root.catalog["schedule-meeting.end"] || "Fim"; color: root.theme.muted; font.pixelSize: 10; Layout.preferredWidth: 56 }
            TextField { Layout.fillWidth: true; placeholderText: root.catalog["calendar-page.scheduleDate"]; text: root.endDate; inputMask: "9999-99-99"; onTextChanged: root.endDate = text }
            TextField { visible: !root.allDay; Layout.preferredWidth: 82; placeholderText: "HH:MM"; text: root.endTime; inputMask: "99:99"; onTextChanged: root.endTime = text }
        }
        RowLayout {
            Layout.fillWidth: true
            Text { text: root.catalog["schedule-meeting.reminder"] || "Lembrete"; color: root.theme.muted; font.pixelSize: 10; Layout.preferredWidth: 56 }
            ComboBox {
                Layout.fillWidth: true
                model: root.reminderOptions()
                textRole: "label"
                currentIndex: {
                    const options = root.reminderOptions()
                    for (let i = 0; i < options.length; ++i)
                        if (options[i].value === root.reminderMinutes) return i
                    return 0
                }
                onActivated: function(index) { root.reminderMinutes = model[index].value }
            }
        }
        Text {
            visible: root.editingEventId.length > 0
            text: root.catalog["schedule-meeting.keepAttendees"] || "Os convidados existentes serão mantidos."
            color: root.theme.muted; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true
        }
        Text {
            visible: root.editingEventId.length === 0
            text: root.catalog["schedule-meeting.guests"] || "Convidados (opcional)"
            color: root.theme.muted; font.pixelSize: 10
        }
        TextArea {
            visible: root.editingEventId.length === 0
            Layout.fillWidth: true; Layout.preferredHeight: 62
            placeholderText: root.catalog["schedule-meeting.guestsPlaceholder"]
            text: root.guests; wrapMode: TextEdit.Wrap
            onTextChanged: root.guests = text
        }
        RowLayout {
            visible: root.editingEventId.length === 0
            Layout.fillWidth: true
            Button {
                text: root.catalog["schedule-meeting.availability"] || "Verificar disponibilidade"
                enabled: root.validDate(root.startDate, root.startTime) && root.validDate(root.endDate, root.endTime) && root.guestAddresses().length > 0 && root.guestAddresses().length <= 10 && root.validGuestList()
                onClicked: {
                    const addresses = root.guestAddresses()
                    root.availabilityData = ({})
                    root.availabilityRequested(JSON.stringify(addresses), root.startDate + "T" + root.startTime + ":00", root.endDate + "T" + root.endTime + ":00")
                }
            }
            Text {
                Layout.fillWidth: true
                color: root.theme.muted
                font.pixelSize: 10
                wrapMode: Text.Wrap
                text: {
                    const rows = root.availabilityData.schedules || []
                    if (!rows.length) return ""
                    return rows.map(row => {
                        const conflicts = row.scheduleItems || []
                        return (row.scheduleId || "") + ": " + (conflicts.length ? conflicts.filter(item => !["free", "workingElsewhere"].includes(item.status)).map(item => {
                            const begin = item.start && item.start.dateTime ? new Date(item.start.dateTime).toLocaleTimeString(Qt.locale(root.localeCode), "HH:mm") : ""
                            const finish = item.end && item.end.dateTime ? new Date(item.end.dateTime).toLocaleTimeString(Qt.locale(root.localeCode), "HH:mm") : ""
                            return item.status + (begin ? " " + begin + "–" + finish : "")
                        }).join(", ") || "Sem conflitos" : "Sem conflitos")
                    }).join("\n")
                }
            }
        }
        Text {
            visible: root.editingEventId.length === 0 && root.guests.trim().length > 0 && !root.validGuestList()
            text: root.catalog["schedule-meeting.guestsValidation"] || "Confira os e-mails dos convidados (até 100)."
            color: root.theme.danger; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true
        }
        Text {
            visible: root.titleDraft.trim().length > 0 && !root.validDraft()
            text: root.catalog["schedule-meeting.invalidNew"] || "Confira a data e os horários da reunião."
            color: root.theme.danger; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true
        }
        Text {
            visible: root.saveIssue.length > 0
            text: root.saveIssue
            color: root.theme.danger; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true
        }
    }

    footer: DialogButtonBox {
        alignment: Qt.AlignRight
        Button {
            text: root.catalog["schedule-meeting.cancel"] || "Cancelar"
            enabled: !root.saving
            DialogButtonBox.buttonRole: DialogButtonBox.RejectRole
        }
        Button {
            text: root.saving
                ? (root.catalog["schedule-meeting.scheduling"] || "Agendando…")
                : root.catalog["schedule-meeting.schedule"] || "Agendar reunião"
            highlighted: true
            enabled: root.validDraft() && !root.saving
            DialogButtonBox.buttonRole: DialogButtonBox.AcceptRole
        }
        onRejected: root.close()
        onAccepted: {
            const start = root.parsedStart()
            const day = (start.getUTCDay() + 6) % 7
            const people = root.guests.trim()
            const replaceTitle = root.editingTitle
            root.saving = true
            root.saveIssue = ""
            root.meetingScheduled(root.titleDraft.trim(), root.startTime, people, day, root.startDate, replaceTitle, root.startDate + "T" + (root.allDay ? "00:00" : root.startTime) + ":00", root.endDate + "T" + (root.allDay ? "00:00" : root.endTime) + ":00", root.reminderMinutes, root.editingEventId, root.transactionId, root.allDay)
        }
    }
}
