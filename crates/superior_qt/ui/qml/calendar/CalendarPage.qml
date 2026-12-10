import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Effects
import QtQuick.Layouts
import Superior.Teams.Backend 1.0
import "../i18n/BackendIssue.js" as BackendIssue
import "../"

// Calendar presentation; event data and Graph synchronization live in AppBackend.
Item {
    id: root

    function openScheduleDialog() { scheduleDialog.openForNew() }

    required property var theme
    required property var catalog
    required property string localeCode
    required property var eventsModel
    property var categories: []
    required property bool dark
    required property string view
    required property int monthOffset
    required property int firstDayOfWeek
    required property int weekOffset
    required property int dayOffset
    required property var rangeTitle
    required property var weekStartDate
    required property var dayLongTitle
    required property var monthTitle
    required property var dayLabel
    required property var dayVisible
    required property var eventDateVisible
    required property var weekdayHeader
    required property var monthGridDayCount
    required property var monthGridDate

    property string pendingDeleteTitle: ""
    property string pendingDeleteEventId: ""
    property string contextMenuEventId: ""
    property string contextMenuSeriesId: ""
    property string contextMenuTitle: ""
    property string contextOccurrenceDate: ""
    property string pendingForwardEventId: ""
    property string pendingForwardTitle: ""
    property string selectedEventId: ""
    property real eventAnchorX: 0
    property real eventAnchorLeftX: 0
    property real eventAnchorRightX: 0
    property real eventAnchorY: 0
    property bool hasEventAnchor: false
    property bool eventDetailHasAnchor: false
    property bool eventAnchorInSidebar: false
    property bool eventDetailAnchorInSidebar: false

    signal moveRequested(int direction)
    signal todayRequested()
    signal refreshRequested()
    signal viewRequested(string nextView)
    signal eventRequested(string eventId, string title, string occurrenceDate)
    signal dayRequested(var date)
    signal quickMeetingRequested(string title)
    signal eventJoinRequested(string joinUrl)
    signal meetingScheduled(string title, string hour, string people, int day, string date, string replaceTitle, string startsAt, string endsAt, int reminder, string replaceEventId, string transactionId, bool allDay)
    signal actionRequested(string title, string action, string eventId, string payloadJson)
    signal availabilityRequested(string addressesJson, string startsAt, string endsAt)
    signal saveCalendarFileRequested(string fileUrl, string contents)
    property var availabilityData: ({})
    property int scheduleRevisionBeforeSave: 0
    property string pendingCalendarFileContents: ""
    signal conversationRequested(string chatId)
    signal quickMeetingLinkRequested(string title)

    function setQuickMeetingLink(url, issue) {
        quickMeetingDialog.setShareResult(url, issue)
    }

    function positionOpenEventDetail() {
        if (!eventDetails.visible) return
        const gap = root.eventDetailAnchorInSidebar ? 48 : 10
        if (root.eventDetailHasAnchor) {
            const popupWidth = eventDetails.width
            const nearRightEdge = root.eventAnchorLeftX > root.width * 0.68
            const rightX = root.eventAnchorRightX + gap
            const leftX = root.eventAnchorLeftX - popupWidth - gap
            eventDetails.x = nearRightEdge && leftX >= 12 ? leftX : rightX + popupWidth <= root.width - 12 ? rightX : Math.max(12, leftX)
            eventDetails.y = Math.max(12, Math.min(root.eventAnchorY, root.height - eventDetails.height - 12))
        } else {
            eventDetails.x = Math.max(8, (root.width - eventDetails.width) / 2)
            eventDetails.y = Math.max(8, (root.height - eventDetails.height) / 2)
        }
    }

    function openEventDetail(title, occurrenceDate, eventId) {
        const eventIndex = root.eventIndexForTitle(title, occurrenceDate, eventId)
        const found = eventIndex >= 0 ? eventsModel.get(eventIndex) : null
        if (!found) return
        root.contextOccurrenceDate = occurrenceDate || root.eventDateFor(found)
        root.selectedEventTitle = found.title
        root.selectedEventDate = root.contextOccurrenceDate
        root.selectedEventId = found.eventId || ""
        eventDetails.hostItem = root
        eventDetails.eventId = found.eventId || found.title
        eventDetails.seriesMasterId = found.seriesMasterId || ""
        eventDetails.cancelled = found.cancelled === true
        eventDetails.eventTitle = found.title
        eventDetails.eventTime = found.allDay ? (root.catalog["calendar.eventPopover.allDay"] || "Dia todo") : found.hour + " – " + (found.endHour || root.eventEndTime(found.hour, found.durationMinutes))
        eventDetails.eventDate = Qt.locale(root.localeCode).toString(new Date(root.contextOccurrenceDate + "T12:00:00Z"), "ddd, d 'de' MMM 'de' yy")
        eventDetails.attendees = []
        eventDetails.attendeesLoading = !!found.eventId
        if (found.eventId) root.actionRequested(title, "loadAttendees", found.eventId, "{}")
        eventDetails.attendeeIssue = ""
        eventDetails.participantsOpen = false
        eventDetails.chatTarget = found.chatTarget || ""
        eventDetails.joinUrl = found.joinUrl || ""
        eventDetails.location = found.location || (!found.cancelled && found.joinUrl ? (root.catalog["calendar.eventPopover.teamsMeeting"] || "Reuniões do Microsoft Teams") : (root.catalog["calendar.eventPopover.noLocation"] || "Local não informado"))
        eventDetails.description = found.description || ""
        eventDetails.organizerName = found.organizerName || root.catalog["calendar.eventPopover.organizer"] || "Organizador"
        eventDetails.isOrganizer = found.isOrganizer === true
        eventDetails.allDay = found.allDay === true
        eventDetails.repeatRule = found.repeatRule || "none"
        eventDetails.response = found.response || "none"
        eventDetails.comment = ""
        eventDetails.sendEmail = true
        eventDetails.replyScope = "occurrence"
        eventDetails.expanded = false
        eventDetails.moreOpen = false
        root.eventDetailHasAnchor = root.hasEventAnchor
        root.eventDetailAnchorInSidebar = root.eventAnchorInSidebar
        const popupHeight = Math.min(root.height - 24, Math.max(330, eventDetails.contentItem.implicitHeight + 24))
        if (root.hasEventAnchor) {
            const popupWidth = eventDetails.width
            const gap = root.eventDetailAnchorInSidebar ? 48 : 10
            const nearRightEdge = root.eventAnchorLeftX > root.width * 0.68
            const rightX = root.eventAnchorRightX + gap
            const leftX = root.eventAnchorLeftX - popupWidth - gap
            eventDetails.x = nearRightEdge && leftX >= 12 ? leftX : rightX + popupWidth <= root.width - 12 ? rightX : Math.max(12, leftX)
            eventDetails.y = Math.max(12, Math.min(root.eventAnchorY, root.height - popupHeight - 12))
        } else {
            eventDetails.x = Math.max(8, (root.width - eventDetails.width) / 2)
            eventDetails.y = Math.max(8, (root.height - popupHeight) / 2)
        }
        root.hasEventAnchor = false
        eventContextMenu.close()
        eventDetails.open()
    }
    function eventDateFor(item) {
        const start = root.weekStartDate()
        const mondayOffset = (item.day + 1 - root.firstDayOfWeek + 7) % 7
        return new Date(Date.UTC(start.getUTCFullYear(), start.getUTCMonth(), start.getUTCDate() + root.weekOffset * 7 + mondayOffset)).toISOString().slice(0, 10)
    }
    function openScheduleForEvent(title, copy, occurrenceDate, eventId) {
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if ((eventId && item.eventId !== eventId) || (!eventId && item.title !== title) || (occurrenceDate && item.eventDate && item.eventDate !== occurrenceDate)) continue
            const date = item.eventDate && item.eventDate.length ? item.eventDate : occurrenceDate || eventDateFor(item)
            scheduleDialog.openForEvent(copy ? item.title + (root.catalog["calendar-menu.copySuffix"] || " (copy)") : item.title, date, item.hour, item.accountEndsAt, "", copy ? "" : item.title, item.durationMinutes, item.reminderMinutesBeforeStart, copy ? "" : item.eventId, item.allDay)
            return
        }
    }
    function updateEventField(title, field, value) {
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if ((root.contextMenuEventId ? item.eventId !== root.contextMenuEventId : item.title !== title)
                || (root.contextOccurrenceDate && item.eventDate !== root.contextOccurrenceDate)) continue
            let patch
            if (field === "showAs") patch = { showAs: value }
            else if (field === "category") {
                let categories = []
                try { categories = JSON.parse(item.categoriesJson || "[]") } catch (error) { categories = (item.category || "").split(", ").filter(Boolean) }
                const index = categories.indexOf(value)
                if (index >= 0) categories.splice(index, 1); else categories.push(value)
                patch = { categories: categories }
            } else patch = { sensitivity: value ? "private" : "normal" }
            root.actionRequested(title, "personal", item.eventId || "", JSON.stringify(patch))
            break
        }
    }
    function contextIsRecurring() {
        const index = root.eventIndexForTitle(root.contextMenuTitle, root.contextOccurrenceDate, root.contextMenuEventId)
        return index >= 0 && eventsModel.get(index).repeatRule !== "none"
    }
    function openEventContext(title, occurrenceDate, x, y, leftX, rightX, topY, sidebarAnchor, eventId) {
        root.contextMenuTitle = title
        root.contextOccurrenceDate = occurrenceDate
        root.selectedEventTitle = title
        root.selectedEventDate = occurrenceDate
        root.selectedEventId = eventId || ""
        root.eventAnchorX = x
        root.eventAnchorY = topY
        root.eventAnchorLeftX = leftX
        root.eventAnchorRightX = rightX
        root.eventAnchorInSidebar = sidebarAnchor === true
        root.hasEventAnchor = true
        eventDetails.close()
        root.contextMenuEventId = eventId || ""
        const index = root.eventIndexForTitle(title, occurrenceDate, eventId)
        const item = index >= 0 ? eventsModel.get(index) : null
        if (!item) return
        root.contextMenuEventId = item.eventId || ""
        root.contextMenuSeriesId = item.seriesMasterId || ""
        eventContextMenu.eventTitle = item.title
        eventContextMenu.repeatRule = item.repeatRule || "none"
        eventContextMenu.showAs = item.showAs || "busy"
        eventContextMenu.category = item.category || ""
        eventContextMenu.isPrivate = item.isPrivate === true
        eventContextMenu.hasJoin = !!item.joinUrl
        eventContextMenu.openAt(x, y)
    }
    function applyCalendarAttendees(json) {
        if (!eventDetails.visible) return
        let rows = []
        let result = {}
        try { result = JSON.parse(json || "{}") } catch (error) { result = ({}) }
        if (result.eventId && result.eventId !== eventDetails.eventId) return
        rows = result.attendees || []
        eventDetails.attendees = rows.map(function(row) {
            return {
                name: row.emailAddress && row.emailAddress.name || row.emailAddress && row.emailAddress.address || "",
                email: row.emailAddress && row.emailAddress.address || "",
                attendeeType: row.type || "required",
                response: row.status && row.status.response || "notResponded"
            }
        })
        eventDetails.attendeesLoading = false
        eventDetails.attendeesHidden = result.hiddenByEvent === true
        eventDetails.attendeesTruncated = result.truncated === true
        eventDetails.attendeeIssue = BackendIssue.format(result.issue || "", root.catalog)
    }

    function localizeBackendText(value) {
        return String(value || "").replace("⟪i18n:calls.meetingUntitled⟫", root.catalog["calls.meetingUntitled"] || "Untitled meeting")
    }

    function applyCalendarActivity(json) {
        let response = {}
        try { response = JSON.parse(json || "{}") } catch (error) { response = ({}) }
        if (response.action !== activityDialog.pendingAction
                || response.joinUrl !== activityDialog.joinUrl
                || response.recordId !== activityDialog.pendingRecordId) return
        activityDialog.applyData(JSON.stringify(response.result || {}), response.action)
    }

    function escapeIcs(value) { return String(value || "").replace(/\\/g, "\\\\").replace(/\r?\n/g, "\\n").replace(/,/g, "\\,").replace(/;/g, "\\;") }
    function saveEventIcs() {
        const index = root.eventIndexForTitle(root.contextMenuTitle, root.contextOccurrenceDate, root.contextMenuEventId)
        if (index < 0) return
        const event = eventsModel.get(index)
        const start = new Date(event.startsAt || (event.eventDate + "T" + (event.hour || "00:00") + ":00"))
        const end = new Date(event.endsAt || (start.getTime() + Number(event.durationMinutes || 0) * 60000))
        const stamp = value => value.toISOString().replace(/[-:]/g, "").replace(/\.\d{3}Z$/, "Z")
        const dateStamp = value => value.toISOString().slice(0, 10).replace(/-/g, "")
        const allDayStart = String(event.accountStartsAt || event.eventDate).slice(0, 10).replace(/-/g, "")
        const allDayEnd = String(event.accountEndsAt || event.eventEndDate).slice(0, 10).replace(/-/g, "")
        const allDay = event.allDay === true
        const lines = ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//SuperiorTeams//Calendar//", "CALSCALE:GREGORIAN", "BEGIN:VEVENT", "UID:" + escapeIcs(event.eventId), "DTSTAMP:" + stamp(new Date()), allDay ? "DTSTART;VALUE=DATE:" + allDayStart : "DTSTART:" + stamp(start), allDay ? "DTEND;VALUE=DATE:" + allDayEnd : "DTEND:" + stamp(end), "SUMMARY:" + escapeIcs(event.title)]
        if (event.description) lines.push("DESCRIPTION:" + escapeIcs(event.description))
        if (event.location) lines.push("LOCATION:" + escapeIcs(event.location))
        if (event.joinUrl) lines.push("URL:" + escapeIcs(event.joinUrl))
        if (event.category) lines.push("CATEGORIES:" + String(event.category).split(", ").map(escapeIcs).join(","))
        lines.push("CLASS:" + (event.sensitivity === "confidential" ? "CONFIDENTIAL" : event.isPrivate ? "PRIVATE" : "PUBLIC"), "END:VEVENT", "END:VCALENDAR")
        root.pendingCalendarFileContents = lines.join("\r\n") + "\r\n"
        calendarSaveDialog.open()
    }

    function printEvent() {
        const index = root.eventIndexForTitle(root.contextMenuTitle, root.contextOccurrenceDate, root.contextMenuEventId)
        if (index < 0) return
        const event = eventsModel.get(index)
        const escapeHtml = value => String(value || "").replace(/[&<>\"']/g, character => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", "\"": "&quot;", "'": "&#39;" })[character])
        const start = new Date(event.accountStartsAt || event.startsAt || (event.eventDate + "T" + (event.hour || "00:00") + ":00"))
        const end = new Date(start.getTime() + Number(event.durationMinutes || 0) * 60000)
        const time = event.allDay ? "Dia todo" : start.toLocaleString(Qt.locale(root.localeCode)) + " – " + end.toLocaleTimeString(Qt.locale(root.localeCode), "HH:mm")
        const html = "<!doctype html><html><meta charset='utf-8'><title>" + escapeHtml(event.title) + "</title><style>body{font:16px system-ui,sans-serif;max-width:720px;margin:48px auto;color:#222}h1{font-size:24px}.meta{opacity:.7}p{line-height:1.5}</style><h1>" + escapeHtml(event.title) + "</h1><p class='meta'>" + escapeHtml(time) + "</p>" + (event.location ? "<p>Local: " + escapeHtml(event.location) + "</p>" : "") + (event.description ? "<p>" + escapeHtml(event.description).replace(/\n/g, "<br>") + "</p>" : "") + "<script>window.onload=()=>window.print()</script></html>"
        Qt.openUrlExternally("data:text/html;charset=utf-8," + encodeURIComponent(html))
    }


    ScheduleMeetingDialog {
        id: scheduleDialog
        theme: root.theme
        catalog: root.catalog
        localeCode: root.localeCode
        accountNow: root.currentDateTime.toISOString().slice(0, 19)
        onMeetingScheduled: function(title, hour, people, day, date, replaceTitle, startsAt, endsAt, reminder, replaceEventId, transactionId, allDay) {
            root.scheduleRevisionBeforeSave = AppBackend.calendarActionRevision
            root.meetingScheduled(title, hour, people, day, date, replaceTitle, startsAt, endsAt, reminder, replaceEventId, transactionId, allDay)
        }
        onAvailabilityRequested: function(addressesJson, startsAt, endsAt) { root.availabilityRequested(addressesJson, startsAt, endsAt) }
        Connections {
            target: AppBackend
            function onCalendarActionRevisionChanged() {
                if (scheduleDialog.saving && AppBackend.calendarActionRevision !== root.scheduleRevisionBeforeSave) {
                    scheduleDialog.saving = false
                    scheduleDialog.editingTitle = ""
                    scheduleDialog.editingExistingDate = false
                    scheduleDialog.close()
                }
            }
            function onCalendarIssueChanged() {
                if (scheduleDialog.saving && AppBackend.calendarIssue.length) {
                    scheduleDialog.saving = false
                    scheduleDialog.saveIssue = BackendIssue.format(AppBackend.calendarIssue, root.catalog)
                }
            }
            function onCalendarAvailabilityJsonChanged() {
                try { scheduleDialog.availabilityData = JSON.parse(AppBackend.calendarAvailabilityJson) } catch (error) { scheduleDialog.availabilityData = ({}) }
            }
        }
    }

    QuickMeetingDialog {
        id: quickMeetingDialog
        theme: root.theme
        catalog: root.catalog
        onStartRequested: function(title) { quickMeetingDialog.close(); root.quickMeetingRequested(title) }
        onShareLinkRequested: function(title) { root.quickMeetingLinkRequested(title) }
    }

    CalendarActivityDialog {
        id: activityDialog
        theme: root.theme
        catalog: root.catalog
        localeCode: root.localeCode
    }

    CalendarEventDialog {
        id: eventDetails
        theme: root.theme
        catalog: root.catalog
        eventTitle: ""
        eventTime: ""
        eventDate: ""
        attendeesSummary: ""
        onOpened: root.positionOpenEventDetail()
        onJoinRequested: function(title) { if (eventDetails.effectiveJoinUrl) root.eventJoinRequested(eventDetails.effectiveJoinUrl); eventDetails.close() }
        onChatRequested: function(title, chatId) { root.conversationRequested(chatId); eventDetails.close() }
        onResponseRequested: function(title, response, comment, sendEmail, eventId) {
            root.actionRequested(title, response === "accepted" ? "accept" : response === "tentative" || response === "tentativelyAccepted" ? "tentativelyAccept" : "decline", eventId, JSON.stringify({ comment: comment, sendResponse: sendEmail }))
        }
        onMoreActionRequested: function(title, action) {
            if (action === "delete") { root.pendingDeleteTitle = title; root.pendingDeleteEventId = eventDetails.eventId; deleteEventDialog.open() }
            else if (action === "edit") root.openScheduleForEvent(title, false, root.contextOccurrenceDate, eventDetails.eventId)
            else if (action === "duplicate") root.actionRequested(title, "duplicate", eventDetails.eventId, JSON.stringify({ fallbackTitle: root.catalog["calls.meetingUntitled"], copySuffix: root.catalog["calendar-menu.copySuffix"] }))
            else if (action === "transcript" || action === "attendance") activityDialog.openFor(action, title, eventDetails.joinUrl)
            else if (action === "participants") { eventDetails.participantsOpen = true; eventDetails.attendeesLoading = true; root.actionRequested(title, "loadAttendees", eventDetails.eventId, "{}") }
            else root.actionRequested(title, action, eventDetails.eventId, "{}")
        }
    }

    Dialog {
        id: forwardEventDialog
        modal: true
        title: root.catalog["calendar-menu.forwardInvite"] || "Encaminhar convite"
        standardButtons: Dialog.Ok | Dialog.Cancel
        width: Math.min(440, root.width - 32)
        anchors.centerIn: parent
        contentItem: ColumnLayout {
            spacing: 10
            Text { text: root.pendingForwardTitle; color: root.theme.appText; font.pixelSize: 13; Layout.fillWidth: true; elide: Text.ElideRight }
            TextField { id: forwardRecipients; Layout.fillWidth: true; placeholderText: root.catalog["calendar-menu.emailPlaceholder"] || "E-mails separados por vírgula ou ponto e vírgula" }
            TextArea { id: forwardComment; Layout.fillWidth: true; Layout.preferredHeight: 84; placeholderText: root.catalog["calendar-menu.optionalMessage"] || "Mensagem opcional"; wrapMode: TextEdit.Wrap }
        }
        onAccepted: {
            const recipients = forwardRecipients.text.split(/[;,\n]+/).map(value => value.trim()).filter(Boolean)
            root.actionRequested(root.pendingForwardTitle, "forward", root.pendingForwardEventId, JSON.stringify({ recipients: recipients, comment: forwardComment.text }))
            forwardRecipients.clear(); forwardComment.clear()
        }
        onRejected: { forwardRecipients.clear(); forwardComment.clear() }
    }

    FileDialog {
        id: calendarSaveDialog
        title: root.catalog["calendar-menu.saveIcs"] || "Salvar como .ics"
        fileMode: FileDialog.SaveFile
        nameFilters: ["iCalendar (*.ics)"]
        defaultSuffix: "ics"
        onAccepted: root.saveCalendarFileRequested(selectedFile.toString(), root.pendingCalendarFileContents)
    }

    Connections {
        target: activityDialog
        function onRequestData(action, joinUrl, recordId) {
            activityDialog.pendingAction = action
            root.actionRequested(activityDialog.eventTitle, action, joinUrl, JSON.stringify({ recordId: recordId }))
        }
    }

    Connections {
        target: eventDetails
        function onHeightChanged() { root.positionOpenEventDetail() }
        function onWidthChanged() { root.positionOpenEventDetail() }
        function onExpandedChanged() { root.positionOpenEventDetail() }
    }

    Dialog {
        id: deleteEventDialog
        title: root.catalog["calendar-menu.deleteOccurrence"] || root.catalog["calendar.eventPopover.delete"]
        modal: true
        standardButtons: Dialog.Yes | Dialog.Cancel
        anchors.centerIn: parent
        width: 390
        onAccepted: { root.actionRequested(root.pendingDeleteTitle, "delete", root.pendingDeleteEventId, "{}"); root.pendingDeleteTitle = ""; root.pendingDeleteEventId = "" }
        onRejected: { root.pendingDeleteTitle = ""; root.pendingDeleteEventId = "" }
        contentItem: Text {
            text: (root.catalog["calendar-menu.deleteOccurrence"] || root.catalog["calendar.eventPopover.delete"]) + " — “" + root.pendingDeleteTitle + "”"
            color: root.theme.appText; wrapMode: Text.Wrap
            Layout.preferredWidth: 350
        }
    }

    CalendarEventContextMenu {
        id: eventContextMenu
        hostItem: root
        theme: root.theme
        catalog: root.catalog
        eventTitle: ""
        repeatRule: "none"
        showAs: "busy"
        category: ""
        isPrivate: false
        hasJoin: false
        categoryNames: root.categories.map(function(category) { return category.name })
        onPrintRequested: root.printEvent()
        onOpenRequested: root.openEventDetail(root.contextMenuTitle, root.contextOccurrenceDate, root.contextMenuEventId)
        onJoinRequested: { const index = root.eventIndexForTitle(root.contextMenuTitle, root.contextOccurrenceDate, root.contextMenuEventId); if (index >= 0 && eventsModel.get(index).joinUrl) root.eventJoinRequested(eventsModel.get(index).joinUrl) }
        onForwardRequested: { root.pendingForwardTitle = root.contextMenuTitle; root.pendingForwardEventId = root.contextMenuEventId; forwardEventDialog.open() }
        onShowAsRequested: function(value) { root.updateEventField(root.contextMenuTitle, "showAs", value) }
        onCategorizeRequested: function(value) { root.updateEventField(root.contextMenuTitle, "category", value) }
        onPrivateRequested: function(value) { root.updateEventField(root.contextMenuTitle, "isPrivate", value) }
        onDuplicateRequested: root.actionRequested(root.contextMenuTitle, "duplicate", root.contextMenuEventId, JSON.stringify({ fallbackTitle: root.catalog["calls.meetingUntitled"], copySuffix: root.catalog["calendar-menu.copySuffix"] }))
        onSaveIcsRequested: root.saveEventIcs()
        onDeleteRequested: function(series) {
            root.pendingDeleteEventId = series && root.contextMenuSeriesId.length ? root.contextMenuSeriesId : root.contextMenuEventId
            root.pendingDeleteTitle = root.contextMenuTitle
            deleteEventDialog.open()
        }
    }

    property string selectedDayKey: ""
    property string todayDateKey: ""
    property string accountNow: ""
    property string selectedEventTitle: ""
    property string selectedEventDate: ""
    property string overflowDayKey: ""
    property var overflowEvents: []
    property real overflowAnchorX: 0
    property real overflowAnchorY: 0
    property bool overflowOpensLeft: false
    // The month grid contains only 35 or 42 dates. Index occurrences once per
    // loaded calendar range and let each cell create delegates only for the
    // events it actually displays. Overflow still retains every occurrence.
    property var monthEventIndex: ({})
    property int miniMonthOffset: 0
    property int hoveredHour: -1
    // accountNow is a wall clock string. Treat it as UTC only as a carrier so
    // getHours/getMinutes and dateKey return the account's clock fields on any
    // host timezone without applying the workstation offset a second time.
    property var currentDateTime: root.accountNow.length ? new Date(root.accountNow + "Z") : new Date()
    onAccountNowChanged: if (root.accountNow.length) root.currentDateTime = new Date(root.accountNow + "Z")

    function scheduleMonthEventIndexRebuild() { monthEventIndexTimer.restart() }
    function rebuildMonthEventIndex() {
        const index = ({})
        const dayCount = root.monthGridDayCount()
        const dates = []
        for (let dayIndex = 0; dayIndex < dayCount; ++dayIndex) {
            const date = root.monthGridDate(dayIndex)
            const key = root.dateKey(date)
            dates.push({ date: date, key: key })
            index[key] = []
        }
        for (let eventIndex = 0; eventIndex < eventsModel.count; ++eventIndex) {
            const item = eventsModel.get(eventIndex)
            for (const day of dates) {
                if (root.eventDateVisible(item.day, day.date, item.eventDate, item.repeatRule,
                                          item.excludedDates, item.eventEndDate, item.endHour, item.allDay))
                    index[day.key].push(eventIndex)
            }
        }
        for (const key of Object.keys(index)) {
            index[key].sort(function(leftIndex, rightIndex) {
                const left = eventsModel.get(leftIndex)
                const right = eventsModel.get(rightIndex)
                return String(left.hour).localeCompare(String(right.hour))
                    || String(left.title).localeCompare(String(right.title))
                    || String(left.eventId).localeCompare(String(right.eventId))
            })
        }
        root.monthEventIndex = index
    }
    Timer {
        id: monthEventIndexTimer
        interval: 0
        repeat: false
        onTriggered: root.rebuildMonthEventIndex()
    }
    Connections {
        target: root.eventsModel
        function onCountChanged() { root.scheduleMonthEventIndexRebuild() }
        function onDataChanged() { root.scheduleMonthEventIndexRebuild() }
    }
    onMonthOffsetChanged: scheduleMonthEventIndexRebuild()
    onFirstDayOfWeekChanged: scheduleMonthEventIndexRebuild()
    onTodayDateKeyChanged: scheduleMonthEventIndexRebuild()
    onLocaleCodeChanged: scheduleMonthEventIndexRebuild()
    Component.onCompleted: scheduleMonthEventIndexRebuild()

    Timer {
        interval: 60000
        repeat: true
        running: true
        onTriggered: root.currentDateTime = new Date(root.currentDateTime.getTime() + interval)
    }

    function dateKey(date) { return date.toISOString().slice(0, 10) }
    function selectedKey() {
        if (root.selectedDayKey.length) return root.selectedDayKey
        if (root.todayDateKey.length) return root.todayDateKey
        const now = new Date()
        return root.dateKey(new Date(Date.UTC(now.getFullYear(), now.getMonth(), now.getDate(), 12)))
    }
    function selectedDate() {
        if (root.selectedDayKey.length) return new Date(root.selectedDayKey + "T12:00:00Z")
        const start = root.weekStartDate()
        return new Date(Date.UTC(start.getUTCFullYear(), start.getUTCMonth(), start.getUTCDate() + root.weekOffset * 7 + root.dayOffset, 12))
    }
    function navigatePeriod(direction) {
        const current = root.selectedDate()
        let next
        if (root.view === "Mês") {
            const targetMonth = current.getUTCMonth() + direction
            const lastDay = new Date(Date.UTC(current.getUTCFullYear(), targetMonth + 1, 0, 12)).getUTCDate()
            next = new Date(Date.UTC(current.getUTCFullYear(), targetMonth, Math.min(current.getUTCDate(), lastDay), 12))
        } else {
            next = new Date(Date.UTC(current.getUTCFullYear(), current.getUTCMonth(), current.getUTCDate() + direction * (root.view === "Semana" ? 7 : 1), 12))
        }
        root.selectedDayKey = root.dateKey(next)
        root.dayRequested(next)
    }
    function eventCountFor(date) {
        const key = root.dateKey(date)
        if (Object.prototype.hasOwnProperty.call(root.monthEventIndex, key))
            return root.monthEventIndex[key].length
        let count = 0
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (root.eventDateVisible(item.day, date, item.eventDate, item.repeatRule, item.excludedDates, item.eventEndDate, item.endHour, item.allDay)) ++count
        }
        return count
    }
    function allDayRowHeight() {
        let maxCount = 0
        const columns = root.view === "Dia" ? 1 : 7
        for (let column = 0; column < columns; ++column) {
            const items = root.eventsForDate(root.eventDateForColumn(column))
            let count = 0
            for (const item of items) if (item.allDay) ++count
            maxCount = Math.max(maxCount, count)
        }
        return maxCount ? 8 + Math.min(maxCount, 3) * 28 : 0
    }
    function timedPlacementsForDate(date) {
        const dateKeyValue = root.dateKey(date)
        const rows = []
        const placements = ({})
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (item.allDay || item.durationMinutes <= 0 || !root.eventDateVisible(item.day, date, item.eventDate, item.repeatRule, item.excludedDates, item.eventEndDate, item.endHour, false)) continue
            const startMinute = item.eventDate && dateKeyValue > item.eventDate ? 0 : Number(item.hour.slice(0, 2)) * 60 + Number(item.hour.slice(3, 5))
            const rawEnd = Number(item.endHour.slice(0, 2)) * 60 + Number(item.endHour.slice(3, 5))
            const endMinute = item.eventEndDate && dateKeyValue < item.eventEndDate ? 1440 : rawEnd
            rows.push({ eventId: item.eventId, startMinute, endMinute: Math.max(startMinute + 1, endMinute), lane: 0, laneCount: 1 })
        }
        rows.sort((a, b) => a.startMinute - b.startMinute || a.endMinute - b.endMinute || a.eventId.localeCompare(b.eventId))
        let clusterStart = 0
        while (clusterStart < rows.length) {
            let clusterEnd = clusterStart + 1
            let furthestEnd = rows[clusterStart].endMinute
            while (clusterEnd < rows.length && rows[clusterEnd].startMinute < furthestEnd) {
                furthestEnd = Math.max(furthestEnd, rows[clusterEnd].endMinute)
                ++clusterEnd
            }
            const laneEnds = []
            for (let index = clusterStart; index < clusterEnd; ++index) {
                let lane = laneEnds.findIndex(end => end <= rows[index].startMinute)
                if (lane < 0) lane = laneEnds.length
                laneEnds[lane] = rows[index].endMinute
                rows[index].lane = lane
            }
            const count = Math.max(1, laneEnds.length)
            for (let index = clusterStart; index < clusterEnd; ++index) rows[index].laneCount = count
            clusterStart = clusterEnd
        }
        for (const row of rows) placements["$" + row.eventId] = row
        return placements
    }
    function formatEventCount(count) { return Qt.locale(root.localeCode).toString(count) }
    function eventIndexForTitle(title, occurrenceDate, eventId) {
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (eventId && item.eventId === eventId && (!occurrenceDate || !item.eventDate || item.eventDate === occurrenceDate)) return i
        }
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (item.title === title && (!occurrenceDate || !item.eventDate || item.eventDate === occurrenceDate)) return i
        }
        return -1
    }
    function eventPositionOnDate(title, date, eventId) {
        let position = 0
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (root.eventDateVisible(item.day, date, item.eventDate, item.repeatRule, item.excludedDates, item.eventEndDate, item.endHour, item.allDay)) {
                if (eventId ? item.eventId === eventId : item.title === title) return position
                ++position
            }
        }
        return position
    }
    function eventEndTime(hour, durationMinutes) {
        const parts = hour.split(":")
        const end = new Date(2000, 0, 1, Number(parts[0]), Number(parts[1]) + durationMinutes)
        return Qt.formatTime(end, "hh:mm")
    }
    function calendarMinuteLabel(minutes) {
        const value = Math.max(0, Math.min(1440, Number(minutes) || 0))
        return String(Math.floor(value / 60)).padStart(2, "0") + ":" + String(value % 60).padStart(2, "0")
    }
    function eventDurationLabel(item) {
        if (item.allDay) return root.catalog["calendar-screen.allDay"] || "Dia todo"
        const minutes = Math.max(0, Number(item.durationMinutes) || 0)
        const hours = Math.floor(minutes / 60)
        const remainder = minutes % 60
        const key = hours && remainder ? "calendar.dayOverflow.durationHoursAndMinutes" : hours ? "calendar.dayOverflow.durationHours" : "calendar.dayOverflow.durationMinutes"
        let label = root.catalog[key] || (hours && remainder ? "{hours} h {minutes} min" : hours ? "{hours} h" : "{minutes} min")
        label = label.replace("{hours}", String(hours)).replace("{minutes}", String(remainder || minutes))
        return label
    }
    function positionOverflowPopup() {
        const margin = 8
        const gap = 8
        const rightCandidate = root.overflowAnchorX + gap
        const leftCandidate = root.overflowAnchorX - overflowPopup.width - gap
        const rightFits = rightCandidate + overflowPopup.width <= root.width - margin
        root.overflowOpensLeft = !rightFits && leftCandidate >= margin
        overflowPopup.x = root.overflowOpensLeft
            ? leftCandidate
            : Math.max(margin, Math.min(rightCandidate, root.width - overflowPopup.width - margin))
        overflowPopup.y = Math.max(margin, Math.min(root.overflowAnchorY, root.height - overflowPopup.height - margin))
    }
    function openOverflow(key, anchorItem, anchorX, anchorY) {
        root.overflowDayKey = key
        root.overflowEvents = root.eventsForDate(new Date(key + "T12:00:00Z"))
        root.selectedDayKey = key
        root.dayRequested(new Date(key + "T12:00:00Z"))
        const point = anchorItem.mapToItem(root, anchorX, anchorY)
        root.overflowAnchorX = point.x
        root.overflowAnchorY = point.y
        overflowPopup.open()
        root.positionOverflowPopup()
    }
    function eventsForDate(date) {
        const key = root.dateKey(date)
        if (Object.prototype.hasOwnProperty.call(root.monthEventIndex, key))
            return root.monthEventIndex[key].map(index => eventsModel.get(index))
        const result = []
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (root.eventDateVisible(item.day, date, item.eventDate, item.repeatRule, item.excludedDates, item.eventEndDate, item.endHour, item.allDay)) result.push(item)
        }
        result.sort((a, b) => a.hour.localeCompare(b.hour) || a.title.localeCompare(b.title))
        return result
    }
    function miniMonthDayCount() {
        const now = root.todayDateKey.length ? new Date(root.todayDateKey + "T12:00:00Z") : new Date()
        const first = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth() + root.monthOffset + root.miniMonthOffset, 1, 12))
        const offset = (first.getUTCDay() - root.firstDayOfWeek + 7) % 7
        const days = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth() + 1, 0, 12)).getUTCDate()
        return Math.ceil((offset + days) / 7) * 7
    }
    function upcomingEvents() {
        const now = root.accountNow.length ? new Date(root.accountNow + "Z") : new Date()
        const found = []
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (item.cancelled || !item.endsAt || new Date(item.endsAt).getTime() <= now.getTime()) continue
            if (!item.eventDate || !item.eventDate.length) continue
            const date = new Date(item.eventDate + "T12:00:00Z")
            const parts = item.hour.split(":")
            date.setUTCHours(Number(parts[0]), Number(parts[1]), 0, 0)
            if ((item.allDay || date > now) && (item.excludedDates || "").indexOf("|" + root.dateKey(date) + "|") < 0) found.push({ eventId: item.eventId, title: item.title, hour: item.allDay ? (root.catalog["calendar-screen.allDay"] || "Dia todo") : item.hour, durationMinutes: item.durationMinutes, date: date, key: root.dateKey(date), people: item.people, tint: item.tint, showAs: item.showAs, repeatRule: item.repeatRule, cancelled: item.cancelled })
        }
        found.sort((a, b) => a.date - b.date)
        return found.slice(0, 4)
    }
    function eventDateForColumn(column) {
        const start = root.weekStartDate()
        const offset = root.view === "Dia" ? root.dayOffset : column
        return new Date(Date.UTC(start.getUTCFullYear(), start.getUTCMonth(), start.getUTCDate() + root.weekOffset * 7 + offset, 12))
    }
    function tintFor(showAs, fallback) {
        if (showAs === "tentative") return root.theme.calendarEventTentative
        if (showAs === "outOfOffice") return root.theme.calendarEventOutOfOffice
        if (showAs === "free") return root.theme.brandBright
        if (showAs === "workingElsewhere") return root.theme.calendarEventBusy
        return fallback
    }
    function fillFor(showAs, fallback) {
        if (showAs === "tentative") return root.theme.calendarEventTentativeFill
        if (showAs === "outOfOffice") return root.theme.calendarEventOutOfOfficeFill
        if (showAs === "free") return root.theme.calendarEventFreeFill
        if (showAs === "workingElsewhere") return root.theme.calendarEventWorkingElsewhereFill
        return root.theme.calendarEventBusyFill
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true; Layout.preferredHeight: 58
            Layout.leftMargin: 16; Layout.rightMargin: 16; spacing: 8
            RowLayout {
                spacing: 8
                FluentIcon { name: "CalendarMonthRegular"; tone: "brand"; iconSize: 21 }
                Text { text: root.catalog["calendar-screen.calendar"] || "Calendário"; color: root.theme.appText; font.pixelSize: 17; font.weight: Font.DemiBold }
            }
            Rectangle {
                Layout.preferredWidth: 133; Layout.preferredHeight: 34; radius: 8
                color: root.theme.surface1; border.color: root.theme.line
                RowLayout {
                    anchors.fill: parent; anchors.margins: 2; spacing: 0
                    Button {
                        text: root.catalog["calendar-screen.today"] || "Hoje"
                        Layout.fillWidth: true; Layout.fillHeight: true; hoverEnabled: true
                        onClicked: { root.selectedDayKey = ""; root.todayRequested() }
                        background: Rectangle { radius: 6; color: parent.hovered ? root.theme.surface3 : "transparent" }
                        contentItem: Text { text: parent.text; color: root.theme.appText; font.pixelSize: 11; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                    }
                    Rectangle { Layout.preferredWidth: 1; Layout.preferredHeight: 18; color: root.theme.line }
                    ToolButton { Layout.preferredWidth: 31; Layout.fillHeight: true; hoverEnabled: true; display: AbstractButton.IconOnly; icon.source: "../assets/fluent/ChevronLeftRegular-" + (root.theme.highContrast ? "brand" : root.dark ? "muted" : "light") + ".svg"; icon.width: 16; icon.height: 16; ToolTip.text: root.catalog["calendar-screen.previousPeriod"] || "Período anterior"; onClicked: root.navigatePeriod(-1)
                        HoverHandler { cursorShape: Qt.PointingHandCursor } }
                    ToolButton { Layout.preferredWidth: 31; Layout.fillHeight: true; hoverEnabled: true; display: AbstractButton.IconOnly; icon.source: "../assets/fluent/ChevronRightRegular-" + (root.theme.highContrast ? "brand" : root.dark ? "muted" : "light") + ".svg"; icon.width: 16; icon.height: 16; ToolTip.text: root.catalog["calendar-screen.nextPeriod"] || "Próximo período"; onClicked: root.navigatePeriod(1)
                        HoverHandler { cursorShape: Qt.PointingHandCursor } }
                }
            }
            Text { text: root.view === "Mês" ? root.monthTitle() : root.view === "Dia" ? root.dayLongTitle() : root.rangeTitle(); color: root.theme.appText; font.pixelSize: 14; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.maximumWidth: 260 }
            Item { Layout.fillWidth: true }
            Rectangle {
                radius: 8; color: root.theme.surface1; border.color: root.theme.line
                Layout.alignment: Qt.AlignVCenter
                implicitWidth: viewButtons.implicitWidth + 4; implicitHeight: 32
                Row {
                    id: viewButtons
                    anchors.centerIn: parent; spacing: 0
                    Repeater {
                        model: ["Semana", "Mês", "Dia"]
                        delegate: Button {
                            required property string modelData
                            text: modelData === "Semana" ? root.catalog["calendar-screen.week"] || "Semana" : modelData === "Mês" ? root.catalog["calendar-screen.month"] || "Mês" : root.catalog["calendar-screen.day"] || "Dia"
                            hoverEnabled: true; padding: 9; topPadding: 5; bottomPadding: 5
                            onClicked: root.viewRequested(modelData)
                            background: Rectangle { radius: 6; color: root.view === parent.modelData ? root.theme.surface3 : parent.hovered ? root.theme.surface2 : "transparent" }
                            contentItem: Text { text: parent.text; color: root.view === parent.modelData ? root.theme.appText : root.theme.muted; font.pixelSize: 11; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                        }
                    }
                }
            }
            ToolButton {
                implicitWidth: 32; implicitHeight: 32; padding: 0; hoverEnabled: true
                Layout.alignment: Qt.AlignVCenter
                display: AbstractButton.IconOnly; background: null
                icon.source: "../assets/fluent/ArrowClockwiseRegular-" + (root.theme.highContrast ? "brand" : hovered && root.dark ? "light" : root.dark ? "muted" : hovered ? "brand" : "light") + ".svg"
                icon.width: 16; icon.height: 16
                ToolTip.text: root.catalog["calendar-screen.refresh"] || "Atualizar agenda"
                onClicked: root.refreshRequested()
                HoverHandler { cursorShape: Qt.PointingHandCursor }
            }
            Button {
                implicitWidth: contentItem.implicitWidth + 20; implicitHeight: 32; padding: 0; hoverEnabled: true
                Layout.alignment: Qt.AlignVCenter
                onClicked: quickMeetingDialog.open()
                background: Rectangle { radius: 8; color: parent.hovered ? root.theme.surface2 : "transparent" }
                contentItem: RowLayout {
                    anchors.fill: parent; spacing: 8
                    FluentIcon {
                        name: "VideoRegular"; iconSize: 18
                        Layout.alignment: Qt.AlignVCenter
                        tone: root.theme.highContrast ? "brand" : parent.parent.hovered && root.dark ? "light" : root.dark ? "muted" : parent.parent.hovered ? "brand" : "light"
                    }
                    Text {
                        text: root.catalog["calendar-screen.startNow"] || "Reunir agora"
                        color: parent.parent.hovered ? root.theme.appText : root.theme.muted
                        font.pixelSize: 12; verticalAlignment: Text.AlignVCenter
                        Layout.alignment: Qt.AlignVCenter
                    }
                }
                HoverHandler { cursorShape: Qt.PointingHandCursor }
            }
            Button {
                text: "＋ " + (root.catalog["calendar-screen.newMeeting"] || "Nova reunião")
                implicitHeight: 32; leftPadding: 12; rightPadding: 12; hoverEnabled: true
                Layout.alignment: Qt.AlignVCenter
                onClicked: scheduleDialog.openForNew()
                background: Rectangle { radius: 8; color: parent.hovered ? root.theme.brandHover : root.theme.brand }
                contentItem: Text {
                    text: parent.text; color: root.theme.textOnAccent
                    font.pixelSize: 12; font.weight: Font.DemiBold
                    horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter
                }
                HoverHandler { cursorShape: Qt.PointingHandCursor }
            }
        }
        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.theme.line }

        RowLayout {
            Layout.fillWidth: true; Layout.fillHeight: true; spacing: 0
            Item {
                Layout.fillWidth: true; Layout.fillHeight: true
                visible: root.view !== "Mês"
                ColumnLayout {
                    anchors.fill: parent; spacing: 0
                    RowLayout {
                        Layout.fillWidth: true; Layout.preferredHeight: 58; spacing: 0
                        Item { Layout.preferredWidth: 56 }
                        Repeater {
                            model: root.view === "Dia" ? 1 : 7
                            delegate: Button {
                                required property int index
                                property var date: root.eventDateForColumn(index)
                                Layout.fillWidth: true; Layout.fillHeight: true; padding: 8; hoverEnabled: true
                                onClicked: { root.selectedDayKey = root.dateKey(date); root.dayRequested(date) }
                            background: Rectangle { color: root.dateKey(parent.date) === root.selectedKey() ? root.theme.surface2 : parent.hovered ? root.theme.surface2 : root.theme.surface1; border.color: root.theme.line; border.width: .5 }
                                contentItem: Column {
                                    anchors.centerIn: parent; spacing: 1
                            Text { text: String(parent.parent.date.getUTCDate()); color: root.dateKey(parent.parent.date) === root.selectedKey() ? root.theme.brandBright : root.theme.appText; font.pixelSize: 18; font.weight: Font.Medium; horizontalAlignment: Text.AlignHCenter; anchors.horizontalCenter: parent.horizontalCenter }
                                    Text { text: root.view === "Dia" ? root.dayLongTitle() : root.dayLabel(index); color: root.theme.muted; font.pixelSize: 10; horizontalAlignment: Text.AlignHCenter; anchors.horizontalCenter: parent.horizontalCenter; elide: Text.ElideRight }
                                }
                                HoverHandler { cursorShape: Qt.PointingHandCursor }
                            }
                        }
                    }
                    Flickable {
                        id: allDayScroller
                        visible: root.allDayRowHeight() > 0
                        Layout.fillWidth: true; Layout.preferredHeight: root.allDayRowHeight(); clip: true
                        contentWidth: Math.max(width, 56 + (root.view === "Dia" ? 280 : 7 * 132)); contentHeight: root.allDayRowHeight()
                        onContentXChanged: if (weekScroller.contentX !== contentX) weekScroller.contentX = contentX
                        Row {
                            width: allDayScroller.contentWidth; height: allDayScroller.contentHeight
                            Item {
                                width: 56; height: parent.height
                            Text { anchors.centerIn: parent; text: root.catalog["calendar-screen.allDayRow"] || "Dia todo"; color: root.theme.muted; font.pixelSize: 10; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.WordWrap; width: parent.width - 8 }
                            }
                            Repeater {
                                model: root.view === "Dia" ? 1 : 7
                                delegate: Item {
                                    required property int index
                                    property var dayDate: root.eventDateForColumn(index)
                                    property var dayEvents: root.eventsForDate(dayDate).filter(item => item.allDay)
                                    width: (allDayScroller.contentWidth - 56) / (root.view === "Dia" ? 1 : 7); height: parent.height
                                    Rectangle { anchors.fill: parent; color: root.dateKey(dayDate) === root.selectedDayKey ? Qt.alpha(root.theme.brandBright, .035) : "transparent"; border.color: root.theme.line; border.width: .5 }
                                    Column {
                                        anchors.fill: parent; anchors.margins: 4; spacing: 2
                                        Repeater {
                                            model: Math.min(parent.parent.dayEvents.length, parent.parent.dayEvents.length > 3 ? 2 : 3)
                                            delegate: Rectangle {
                                            required property int index
                                            property var itemData: parent.parent.dayEvents[index]
                                            property bool hovered: allDayEventMouse.containsMouse
                                            width: parent.width; height: 24; radius: 5
                                            color: hovered ? Qt.lighter(root.fillFor(itemData.showAs, itemData.tint), 1.08) : root.fillFor(itemData.showAs, itemData.tint)
                                            border.color: root.selectedEventId === itemData.eventId ? root.theme.brandBright : root.theme.line; border.width: root.selectedEventId === itemData.eventId ? 1.5 : .5
                                            opacity: itemData.cancelled ? .6 : 1
                                            RowLayout {
                                                anchors.fill: parent; anchors.leftMargin: 8; anchors.rightMargin: 5; spacing: 5
                                                Rectangle { Layout.preferredWidth: 3; Layout.fillHeight: true; Layout.margins: 3; radius: 2; color: root.tintFor(itemData.showAs, itemData.tint) }
                                                Text { Layout.fillWidth: true; text: itemData.title; color: root.theme.appText; font.pixelSize: 11; font.strikeout: itemData.cancelled; elide: Text.ElideRight }
                                            }
                                            MouseArea {
                                                id: allDayEventMouse
                                                anchors.fill: parent; acceptedButtons: Qt.LeftButton | Qt.RightButton; hoverEnabled: true; cursorShape: Qt.PointingHandCursor
                                                onClicked: function(mouse) { if (mouse.button === Qt.LeftButton) { root.selectedEventId = itemData.eventId; root.selectedEventTitle = itemData.title; root.selectedEventDate = root.dateKey(parent.parent.parent.dayDate); const p = mapToItem(root, 0, 0); root.eventAnchorX = p.x; root.eventAnchorLeftX = p.x; root.eventAnchorRightX = p.x + width; root.eventAnchorY = p.y; root.eventAnchorInSidebar = false; root.hasEventAnchor = true; root.eventRequested(itemData.eventId, itemData.title, root.selectedEventDate) } }
                                                onPressed: function(mouse) { if (mouse.button === Qt.RightButton) { const p = mapToItem(root, mouse.x, mouse.y); const tl = mapToItem(root, 0, 0); root.openEventContext(itemData.title, root.dateKey(parent.parent.parent.dayDate), p.x, p.y, tl.x, tl.x + width, tl.y, false, itemData.eventId) } }
                                                }
                                            }
                                        }
                                        Button {
                                        id: allDayOverflowButton
                                        visible: parent.parent.dayEvents.length > 3
                                        width: parent.width; height: 20; text: "+" + root.formatEventCount(parent.parent.dayEvents.length - 3); padding: 2
                                        onClicked: root.openOverflow(root.dateKey(parent.parent.dayDate), allDayOverflowButton, width, height / 2)
                                        background: Rectangle { radius: 4; color: parent.hovered ? root.theme.calendarOverflowHoverBackground : root.theme.calendarOverflowBackground }
                                        contentItem: Text { text: parent.text; color: root.theme.brandBright; font.pixelSize: 9; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Flickable {
                        id: weekScroller
                        Layout.fillWidth: true; Layout.fillHeight: true; clip: true
                        contentWidth: Math.max(width, 56 + (root.view === "Dia" ? 280 : 7 * 132)); contentHeight: 24 * 96
                        boundsBehavior: Flickable.StopAtBounds
                        onContentXChanged: if (allDayScroller.contentX !== contentX) allDayScroller.contentX = contentX
                        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
                        Row {
                            width: weekScroller.contentWidth; height: 24 * 96
                            Item {
                                width: 56; height: parent.height
                                Repeater {
                                    model: 24
                                    delegate: Text { required property int index; x: 0; y: index * 96 - 7; width: 48; height: 16; z: 4; horizontalAlignment: Text.AlignRight; verticalAlignment: Text.AlignVCenter; text: ("0" + index).slice(-2) + ":00"; color: root.theme.muted; font.pixelSize: 12 }
                                }
                            }
                            Repeater {
                                model: root.view === "Dia" ? 1 : 7
                                delegate: Item {
                                    id: weekDayColumn
                                    required property int index
                                    property int columnDay: index
                                    property var dayPlacements: root.timedPlacementsForDate(root.eventDateForColumn(columnDay))
                                    width: (weekScroller.contentWidth - 56) / (root.view === "Dia" ? 1 : 7); height: 24 * 96
                                    Rectangle { anchors.fill: parent; color: "transparent"; border.color: root.theme.line; border.width: .5 }
                                    Repeater {
                                        model: 48
                                        delegate: Rectangle {
                                            required property int index
                                            y: index * 48; z: 1; width: parent.width; height: 48
                                            color: (root.dateKey(root.eventDateForColumn(weekDayColumn.columnDay)) === root.selectedDayKey && root.selectedDayKey.length) ? Qt.alpha(root.theme.brandBright, .035) : "transparent"
                                            border.color: root.theme.line; border.width: .35
                                            Rectangle { anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top; height: 1; color: index % 2 === 0 ? root.theme.line : Qt.alpha(root.theme.line, .55) }
                                            MouseArea { anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onEntered: root.hoveredHour = Math.floor(index / 2); onExited: if (root.hoveredHour === Math.floor(index / 2)) root.hoveredHour = -1 }
                                        }
                                    }
                                    Repeater {
                                        model: root.eventsModel
                                        delegate: Rectangle {
                                            required property string eventId
                                            required property int day
                                            required property string hour
                                            required property string title
                                            required property string people
                                            required property string eventDate
                                            required property color tint
                                            required property string repeatRule
                                            required property string showAs
                                            required property int durationMinutes
                                            required property bool allDay
                                            required property bool cancelled
                                            required property string excludedDates
                                            required property string endHour
                                            required property string eventEndDate
                                            property var shownDate: root.eventDateForColumn(weekDayColumn.columnDay)
                                            property string shownDateKey: root.dateKey(shownDate)
                                            property int startMinute: eventDate.length && shownDateKey > eventDate ? 0 : Number(hour.slice(0, 2)) * 60 + Number(hour.slice(3, 5))
                                            property bool occursOnDate: root.eventDateVisible(day, shownDate, eventDate, repeatRule, excludedDates, eventEndDate, endHour, allDay)
                                            property int visibleEndMinute: eventEndDate.length && shownDateKey < eventEndDate ? 1440 : Number(endHour.slice(0, 2)) * 60 + Number(endHour.slice(3, 5))
                                            property var placement: weekDayColumn.dayPlacements["$" + eventId] || ({ lane: 0, laneCount: 1 })
                                            visible: !allDay && durationMinutes > 0 && occursOnDate
                                            x: 3 + (weekDayColumn.width - 6) * placement.lane / placement.laneCount; y: startMinute / 60 * 96 + 2; z: 2; width: Math.max(0, (weekDayColumn.width - 6) / placement.laneCount - 3); height: Math.max(20, Math.max(0, visibleEndMinute - startMinute) / 60 * 96 - 4); radius: 6
                                            color: hovered ? Qt.lighter(root.fillFor(showAs, tint), 1.1) : root.fillFor(showAs, tint); border.color: (root.selectedEventId.length ? root.selectedEventId === eventId : root.selectedEventTitle === title && root.selectedEventDate === shownDateKey) ? root.theme.brandBright : hovered ? Qt.alpha(root.theme.brandBright, .65) : root.theme.line; border.width: (root.selectedEventId.length ? root.selectedEventId === eventId : root.selectedEventTitle === title && root.selectedEventDate === shownDateKey) ? 2 : 1
                                            opacity: cancelled ? .6 : 1
                                            Rectangle {
                                                x: 5; y: 5; width: 4; height: parent.height - 10; radius: 2; clip: true
                                                color: parent.showAs === "tentative" || parent.showAs === "outOfOffice" ? "transparent" : root.tintFor(parent.showAs, parent.tint)
                                                Repeater {
                                                    model: parent.parent.showAs === "tentative" || parent.parent.showAs === "outOfOffice" ? Math.ceil(parent.height / 8) : 0
                                                    delegate: Rectangle { required property int index; width: 2; height: 7; x: -1; y: index * 8; rotation: 35; color: root.tintFor(parent.parent.showAs, parent.parent.tint) }
                                                }
                                            }
                                            Column {
                                                anchors.fill: parent; anchors.leftMargin: 14; anchors.rightMargin: 6; anchors.topMargin: 4; spacing: 2
                                                Text { text: title; color: root.theme.appText; font.pixelSize: 12; font.bold: true; font.strikeout: cancelled; elide: Text.ElideRight; width: parent.width; height: Math.min(16, parent.parent.height - 8) }
                                                Text { visible: parent.parent.height >= 36; text: root.calendarMinuteLabel(startMinute) + " – " + root.calendarMinuteLabel(visibleEndMinute) + (repeatRule !== "none" ? " · Série" : ""); color: root.theme.muted; font.pixelSize: 10; elide: Text.ElideRight; width: parent.width }
                                            }
                                            property bool hovered: eventMouse.containsMouse
                                            MouseArea {
                                                id: eventMouse; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor
                                                onClicked: if (mouse.button === Qt.LeftButton) { root.selectedEventId = eventId; root.selectedEventTitle = title; root.selectedEventDate = root.dateKey(root.eventDateForColumn(weekDayColumn.columnDay)); const anchorTopLeft = eventMouse.mapToItem(root, 0, 0); const anchorBottomRight = eventMouse.mapToItem(root, eventMouse.width, eventMouse.height); root.eventAnchorX = anchorTopLeft.x; root.eventAnchorLeftX = anchorTopLeft.x; root.eventAnchorRightX = anchorBottomRight.x; root.eventAnchorY = anchorTopLeft.y; root.eventAnchorInSidebar = false; root.hasEventAnchor = true; root.eventRequested(eventId, title, root.dateKey(root.eventDateForColumn(weekDayColumn.columnDay))) }
                                                onDoubleClicked: root.openEventDetail(title, root.dateKey(root.eventDateForColumn(weekDayColumn.columnDay)), eventId)
                                                acceptedButtons: Qt.LeftButton | Qt.RightButton
                                                onPressed: function(mouse) {
                                                    if (mouse.button === Qt.RightButton) {
                                                        const point = eventMouse.mapToItem(root, mouse.x, mouse.y)
                                                        const topLeft = eventMouse.mapToItem(root, 0, 0); const bottomRight = eventMouse.mapToItem(root, eventMouse.width, eventMouse.height)
                                                        root.openEventContext(title, root.dateKey(root.eventDateForColumn(weekDayColumn.columnDay)), point.x, point.y, topLeft.x, bottomRight.x, topLeft.y, false, eventId)
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            Rectangle {
                                property var todayDate: root.todayDateKey.length ? new Date(root.todayDateKey + "T12:00:00Z") : root.currentDateTime
                                property int todayColumn: root.view === "Dia" ? 0 : Math.floor((todayDate.getUTCDay() - root.firstDayOfWeek + 7) % 7)
                                visible: root.currentDateTime.getUTCHours() < 24 && root.dateKey(root.eventDateForColumn(todayColumn)) === root.dateKey(todayDate)
                                x: 56 + todayColumn * ((weekScroller.contentWidth - 56) / (root.view === "Dia" ? 1 : 7))
                                y: (root.currentDateTime.getUTCHours() * 60 + root.currentDateTime.getUTCMinutes()) / 60 * 96
                                width: (weekScroller.contentWidth - 56) / (root.view === "Dia" ? 1 : 7)
                                height: 2
                                color: root.theme.brandBright
                                z: 5
                                Rectangle { x: -4; y: -3; width: 8; height: 8; radius: 4; color: parent.color }
                            }
                        }
                        Component.onCompleted: {
                            const now = root.currentDateTime
                            contentY = Math.max(0, ((now.getUTCHours() * 60 + now.getUTCMinutes() - 60) / 60) * 96)
                        }
                    }
                }
            }

            ColumnLayout {
                visible: root.view === "Mês"
                Layout.fillWidth: true; Layout.fillHeight: true; spacing: 0
                RowLayout {
                    Layout.fillWidth: true; Layout.preferredHeight: 28; spacing: 0
                    Repeater { model: 7; delegate: Text { required property int index; Layout.fillWidth: true; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; text: root.weekdayHeader(index); color: root.theme.muted; font.pixelSize: 10; font.weight: Font.DemiBold } }
                }
                GridLayout {
                    Layout.fillWidth: true; Layout.fillHeight: true; columns: 7; rowSpacing: 0; columnSpacing: 0
                    Repeater {
                        model: root.monthGridDayCount()
                        delegate: Rectangle {
                            id: monthDayCell
                            required property int index
                            property var dayDate: root.monthGridDate(index)
                            property string key: root.dateKey(dayDate)
                            property var eventIndices: root.monthEventIndex[key] || []
                            property int count: eventIndices.length
                            property int visibleEventCapacity: count <= Math.floor((height - 30) / 34)
                                ? count : Math.max(0, Math.floor((height - 50) / 34))
                            property var visibleEventIndices: eventIndices.slice(0, visibleEventCapacity)
                            Layout.fillWidth: true; Layout.fillHeight: true; clip: true
                                    color: key === root.selectedKey() ? root.theme.surface2 : root.theme.surface1
                            border.color: root.theme.line; border.width: .5
                            Column {
                                anchors.fill: parent; anchors.leftMargin: 4; anchors.rightMargin: 4; anchors.topMargin: 0; anchors.bottomMargin: 4; spacing: 2
                                Button {
                                    id: monthDayButton
                                    width: parent.width
                                    height: 24
                                    padding: 4
                                    hoverEnabled: true
                                    onClicked: { root.selectedDayKey = key; root.dayRequested(dayDate) }
                                    background: Rectangle { radius: 4; color: monthDayButton.hovered ? root.theme.surface2 : "transparent" }
                                    contentItem: RowLayout {
                                        spacing: 4
                                        Text { text: String(dayDate.getUTCDate()); color: dayDate.getUTCMonth() === root.monthGridDate(Math.min(14, root.monthGridDayCount() - 1)).getUTCMonth() ? root.theme.appText : root.theme.muted; font.pixelSize: 11; font.weight: Font.DemiBold }
                                        Text { text: Qt.locale(root.localeCode).toString(dayDate, "ddd").replace(/[.]$/, ""); color: root.theme.muted; font.pixelSize: 9; Layout.fillWidth: true; elide: Text.ElideRight }
                                    }
                                    HoverHandler { cursorShape: Qt.PointingHandCursor }
                                }
                                Repeater {
                                    model: monthDayCell.visibleEventIndices
                                    delegate: Rectangle {
                                        id: monthEventBlock
                                        required property int modelData
                                        readonly property var eventData: root.eventsModel.get(modelData)
                                        readonly property string eventId: eventData.eventId
                                        readonly property string title: eventData.title
                                        readonly property string hour: eventData.hour
                                        readonly property string repeatRule: eventData.repeatRule
                                        readonly property string showAs: eventData.showAs
                                        readonly property color tint: eventData.tint
                                        readonly property bool allDay: eventData.allDay
                                        readonly property bool cancelled: eventData.cancelled
                                        width: parent.width; height: 32; radius: 4
                                        color: hovered ? Qt.lighter(root.fillFor(showAs, tint), 1.1) : root.fillFor(showAs, tint); opacity: cancelled ? .6 : 1; border.color: (root.selectedEventId.length ? root.selectedEventId === eventId : root.selectedEventTitle === title && root.selectedEventDate === root.dateKey(dayDate)) ? root.theme.brandBright : hovered ? root.theme.brandBright : root.theme.line; border.width: (root.selectedEventId.length ? root.selectedEventId === eventId : root.selectedEventTitle === title && root.selectedEventDate === root.dateKey(dayDate)) ? 1.5 : .5
                                        RowLayout {
                                            anchors.fill: parent; anchors.leftMargin: 8; anchors.rightMargin: 8; spacing: 4
                                            Text { text: allDay ? (root.catalog["calendar-screen.allDay"] || "Dia todo") : hour; color: root.theme.muted; font.pixelSize: 12; font.weight: Font.Medium }
                                            Text { visible: repeatRule !== "none"; text: "↻"; color: root.theme.muted; font.pixelSize: 12 }
                                            Text { Layout.fillWidth: true; text: title; color: root.theme.appText; font.pixelSize: 12; font.strikeout: cancelled; elide: Text.ElideRight }
                                        }
                                        property bool hovered: monthEventMouse.containsMouse
                                        Rectangle {
                                            id: monthEventStripe
                                            x: 1; y: 0; width: 4; height: parent.height; radius: 2; clip: true
                                            color: parent.showAs === "tentative" || parent.showAs === "outOfOffice" ? "transparent" : root.tintFor(parent.showAs, parent.tint)
                                            Repeater {
                                                model: monthEventBlock.showAs === "tentative" || monthEventBlock.showAs === "outOfOffice" ? Math.ceil(monthEventStripe.height / 8) : 0
                                                delegate: Rectangle { required property int index; width: 2; height: 7; x: -1; y: index * 8; rotation: 35; color: root.tintFor(monthEventBlock.showAs, monthEventBlock.tint) }
                                            }
                                        }
                                        MouseArea {
                                            id: monthEventMouse; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; acceptedButtons: Qt.LeftButton | Qt.RightButton
                                            onClicked: function(mouse) { if (mouse.button === Qt.LeftButton) { root.selectedEventId = eventId; root.selectedEventTitle = title; root.selectedEventDate = root.dateKey(dayDate); const anchorTopLeft = monthEventMouse.mapToItem(root, 0, 0); const anchorBottomRight = monthEventMouse.mapToItem(root, monthEventMouse.width, monthEventMouse.height); root.eventAnchorX = anchorTopLeft.x; root.eventAnchorLeftX = anchorTopLeft.x; root.eventAnchorRightX = anchorBottomRight.x; root.eventAnchorY = anchorTopLeft.y; root.eventAnchorInSidebar = false; root.hasEventAnchor = true; root.eventRequested(eventId, title, root.dateKey(dayDate)) } }
                                            onPressed: function(mouse) { if (mouse.button === Qt.RightButton) { const point = monthEventMouse.mapToItem(root, mouse.x, mouse.y); const topLeft = monthEventMouse.mapToItem(root, 0, 0); const bottomRight = monthEventMouse.mapToItem(root, monthEventMouse.width, monthEventMouse.height); root.openEventContext(title, root.dateKey(dayDate), point.x, point.y, topLeft.x, bottomRight.x, topLeft.y, false, eventId) } }
                                        }
                                    }
                                }
                                Button {
                                    id: monthOverflowButton
                                    visible: count > monthDayCell.visibleEventCapacity; text: "+" + root.formatEventCount(count - monthDayCell.visibleEventCapacity); width: parent.width; height: 20; padding: 4; hoverEnabled: true
                                    onClicked: root.openOverflow(key, monthOverflowButton, monthOverflowButton.width, monthOverflowButton.height / 2)
                                    background: Rectangle { radius: 4; color: monthOverflowButton.hovered ? root.theme.calendarOverflowHoverBackground : root.theme.calendarOverflowBackground }
                                    contentItem: Text { text: monthOverflowButton.text; color: root.theme.brandBright; font.pixelSize: 9; font.weight: Font.DemiBold; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                                    HoverHandler { cursorShape: Qt.PointingHandCursor }
                                }
                            }
                            MouseArea { anchors.fill: parent; z: -1; cursorShape: Qt.PointingHandCursor; onClicked: { root.selectedDayKey = key; root.dayRequested(dayDate) } }
                        }
                    }
                }
            }

            ColumnLayout {
                visible: true
                Layout.preferredWidth: 260; Layout.maximumWidth: 260; Layout.fillHeight: true; spacing: 14
                Rectangle { Layout.fillHeight: true; Layout.preferredWidth: 1; color: root.theme.line }
                ColumnLayout {
                    Layout.fillWidth: true; Layout.fillHeight: true; Layout.margins: 14; spacing: 12
                    RowLayout {
                        Layout.fillWidth: true
                        Text { Layout.fillWidth: true; text: { const today = root.todayDateKey.length ? new Date(root.todayDateKey + "T12:00:00Z") : new Date(); return Qt.locale(root.localeCode).toString(new Date(today.getUTCFullYear(), today.getUTCMonth() + root.monthOffset + root.miniMonthOffset, 1), "MMMM 'de' yyyy") } color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
                        ToolButton {
                            implicitWidth: 28; implicitHeight: 28; padding: 0; hoverEnabled: true
                            display: AbstractButton.IconOnly; background: null
                            icon.source: "../assets/fluent/ChevronLeftRegular-" + (root.theme.highContrast ? "brand" : hovered && root.dark ? "light" : root.dark ? "muted" : hovered ? "brand" : "light") + ".svg"
                            icon.width: 16; icon.height: 16
                            ToolTip.text: root.catalog["calendar-screen.previousPeriod"] || "Mês anterior"
                            onClicked: root.miniMonthOffset--
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                        }
                        ToolButton {
                            implicitWidth: 28; implicitHeight: 28; padding: 0; hoverEnabled: true
                            display: AbstractButton.IconOnly; background: null
                            icon.source: "../assets/fluent/ChevronRightRegular-" + (root.theme.highContrast ? "brand" : hovered && root.dark ? "light" : root.dark ? "muted" : hovered ? "brand" : "light") + ".svg"
                            icon.width: 16; icon.height: 16
                            ToolTip.text: root.catalog["calendar-screen.nextPeriod"] || "Próximo mês"
                            onClicked: root.miniMonthOffset++
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                        }
                    }
                    GridLayout {
                        Layout.fillWidth: true; columns: 7; rowSpacing: 4; columnSpacing: 2
                        Repeater {
                            model: 7
                            delegate: Text { required property int index; Layout.fillWidth: true; horizontalAlignment: Text.AlignHCenter; text: root.weekdayHeader(index); color: root.theme.muted; font.pixelSize: 9 }
                        }
                                Repeater {
                                    model: root.miniMonthDayCount()
                            delegate: Button {
                                required property int index
                                property var date: {
                                    const today = root.todayDateKey.length ? new Date(root.todayDateKey + "T12:00:00Z") : new Date(); const first = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth() + root.monthOffset + root.miniMonthOffset, 1, 12));
                                    const start = (first.getUTCDay() - root.firstDayOfWeek + 7) % 7;
                                    return new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth(), 1 - start + index, 12));
                                }
                                Layout.fillWidth: true; Layout.preferredHeight: 25; padding: 0; hoverEnabled: true
                                onClicked: { root.selectedDayKey = root.dateKey(date); root.dayRequested(date) }
                                background: Rectangle { radius: 13; color: root.dateKey(parent.date) === root.selectedKey() ? root.theme.surface3 : parent.hovered ? root.theme.surface3 : "transparent" }
                                contentItem: Text { text: String(parent.date.getUTCDate()); color: root.dateKey(parent.date) === root.selectedKey() ? root.theme.brandBright : parent.date.getUTCMonth() === (root.todayDateKey.length ? new Date(root.todayDateKey + "T12:00:00Z").getUTCMonth() : new Date().getMonth()) + root.monthOffset + root.miniMonthOffset ? root.theme.appText : root.theme.muted; font.pixelSize: 10; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                                HoverHandler { cursorShape: Qt.PointingHandCursor }
                            }
                        }
                    }
                    Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.theme.line }
                    Text { text: (root.catalog["calendar-screen.dayAgenda"] || "AGENDA DO DIA").toLocaleUpperCase(); color: root.theme.muted; font.pixelSize: 10; font.bold: true; font.letterSpacing: 1 }
                    Text { text: Qt.locale(root.localeCode).toString(root.selectedDate(), "dddd, d 'de' MMMM"); color: root.theme.appText; font.pixelSize: 14; font.weight: Font.DemiBold; Layout.fillWidth: true; elide: Text.ElideRight }
                    Text { text: root.eventCountFor(root.selectedDate()) + " " + (root.catalog["calendar-screen.events"] || "eventos"); color: root.theme.brandBright; font.pixelSize: 10 }
                    Rectangle {
                        visible: root.eventCountFor(root.selectedDate()) === 0
                        Layout.fillWidth: true; Layout.preferredHeight: 96; radius: 8; color: root.theme.surface1; border.color: root.theme.line; border.width: 1
                        Column {
                            anchors.centerIn: parent; spacing: 5
                            Text { text: "▦"; color: root.theme.muted; font.pixelSize: 20; anchors.horizontalCenter: parent.horizontalCenter }
                            Text { text: root.catalog["calendar-screen.emptyDay"] || "Nenhum evento neste dia"; color: root.theme.appText; font.pixelSize: 11; font.weight: Font.DemiBold; anchors.horizontalCenter: parent.horizontalCenter }
                            Text { text: root.catalog["calendar-screen.emptyDayHelp"] || "Os eventos do seu calendário aparecerão aqui."; width: 210; wrapMode: Text.Wrap; color: root.theme.muted; font.pixelSize: 9; horizontalAlignment: Text.AlignHCenter; anchors.horizontalCenter: parent.horizontalCenter }
                        }
                    }
                    ListView {
                        id: agendaList; Layout.fillWidth: true; Layout.preferredHeight: Math.min(contentHeight, 360); clip: true; spacing: 8; model: root.eventsForDate(root.selectedDate())
                        delegate: Button {
                            id: agendaEvent
                            required property var modelData
                            width: agendaList.width; height: 82; padding: 10; hoverEnabled: true
                            onClicked: {
                                root.selectedEventTitle = modelData.title
                                root.selectedEventDate = root.dateKey(root.selectedDate())
                                root.selectedEventId = modelData.eventId
                                const anchorTopLeft = agendaEvent.mapToItem(root, 0, 0)
                                root.eventAnchorX = anchorTopLeft.x; root.eventAnchorLeftX = anchorTopLeft.x; root.eventAnchorRightX = anchorTopLeft.x + agendaEvent.width; root.eventAnchorY = anchorTopLeft.y; root.hasEventAnchor = true
                                root.eventAnchorInSidebar = true
                                root.eventRequested(modelData.eventId, modelData.title, root.dateKey(root.selectedDate()))
                            }
                            background: Rectangle { radius: 8; color: agendaEvent.hovered ? Qt.lighter(root.fillFor(agendaEvent.modelData.showAs, agendaEvent.modelData.tint), 1.1) : root.fillFor(agendaEvent.modelData.showAs, agendaEvent.modelData.tint); border.color: root.selectedEventId.length ? (root.selectedEventId === agendaEvent.modelData.eventId ? root.theme.brandBright : root.theme.line) : root.selectedEventTitle === agendaEvent.modelData.title && root.selectedEventDate === root.dateKey(root.selectedDate()) ? root.theme.brandBright : root.theme.line; border.width: root.selectedEventId === agendaEvent.modelData.eventId ? 2 : 1 }
                            contentItem: RowLayout {
                                spacing: 9
                                Rectangle {
                                    id: agendaStripe
                                    Layout.preferredWidth: 4; Layout.fillHeight: true; radius: 2; clip: true
                                    property bool patterned: agendaEvent.modelData.showAs === "tentative" || agendaEvent.modelData.showAs === "outOfOffice"
                                    color: patterned ? "transparent" : root.tintFor(agendaEvent.modelData.showAs, agendaEvent.modelData.tint)
                                    Repeater {
                                        model: agendaStripe.patterned ? Math.ceil(agendaStripe.height / 8) : 0
                                        delegate: Rectangle { required property int index; width: 2; height: 7; x: -1; y: index * 8; rotation: 35; color: root.tintFor(agendaEvent.modelData.showAs, agendaEvent.modelData.tint) }
                                    }
                                }
                                Column { Layout.fillWidth: true; spacing: 4
                                    Text { text: root.localizeBackendText(agendaEvent.modelData.title); width: parent.width; color: root.theme.appText; font.pixelSize: 12; font.bold: true; elide: Text.ElideRight }
                                    Text { text: agendaEvent.modelData.hour + " – " + root.eventEndTime(agendaEvent.modelData.hour, agendaEvent.modelData.durationMinutes) + (agendaEvent.modelData.repeatRule !== "none" ? " · Série" : ""); width: parent.width; color: root.theme.muted; font.pixelSize: 10; elide: Text.ElideRight }
                                    Text { visible: agendaEvent.modelData.people.length > 0; text: agendaEvent.modelData.people; width: parent.width; color: root.theme.muted; font.pixelSize: 10; elide: Text.ElideRight }
                                }
                            }
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            MouseArea {
                                anchors.fill: parent
                                acceptedButtons: Qt.RightButton
                                cursorShape: Qt.PointingHandCursor
                                onPressed: function(mouse) {
                                    const point = mapToItem(root, mouse.x, mouse.y)
                                    const topLeft = agendaEvent.mapToItem(root, 0, 0); const bottomRight = agendaEvent.mapToItem(root, agendaEvent.width, agendaEvent.height)
                                    root.openEventContext(agendaEvent.modelData.title, root.dateKey(root.selectedDate()), point.x, point.y, topLeft.x, bottomRight.x, topLeft.y, true, agendaEvent.modelData.eventId)
                                }
                            }
                        }
                    }
                    Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.theme.line }
                    Text { text: (root.catalog["calendar-screen.upcoming"] || "PRÓXIMOS EVENTOS").toLocaleUpperCase(); color: root.theme.muted; font.pixelSize: 10; font.bold: true; font.letterSpacing: 1 }
                    ListView {
                        Layout.fillWidth: true; Layout.fillHeight: true; clip: true; spacing: 5; model: root.upcomingEvents()
                        delegate: Button {
                            id: upcomingEvent
                            required property var modelData
                            width: parent ? parent.width : 0; height: 32; padding: 0; hoverEnabled: true
                            onClicked: {
                                const date = modelData.date
                                root.selectedDayKey = modelData.key
                                root.selectedEventTitle = modelData.title
                                root.selectedEventDate = modelData.key
                                root.selectedEventId = modelData.eventId
                                root.dayRequested(date)
                                const anchorTopLeft = upcomingEvent.mapToItem(root, 0, 0)
                                root.eventAnchorX = anchorTopLeft.x; root.eventAnchorLeftX = anchorTopLeft.x; root.eventAnchorRightX = anchorTopLeft.x + upcomingEvent.width; root.eventAnchorY = anchorTopLeft.y; root.hasEventAnchor = true
                                root.eventAnchorInSidebar = true
                                root.eventRequested(modelData.eventId, modelData.title, modelData.key)
                            }
                            background: Rectangle { radius: 6; opacity: upcomingEvent.modelData.cancelled ? .6 : 1; color: upcomingEvent.hovered ? Qt.lighter(root.fillFor(upcomingEvent.modelData.showAs, upcomingEvent.modelData.tint), 1.1) : root.fillFor(upcomingEvent.modelData.showAs, upcomingEvent.modelData.tint); border.color: root.selectedEventId.length ? (root.selectedEventId === upcomingEvent.modelData.eventId ? root.theme.brandBright : root.theme.line) : root.selectedEventTitle === upcomingEvent.modelData.title && root.selectedEventDate === upcomingEvent.modelData.key ? root.theme.brandBright : root.theme.line; border.width: root.selectedEventId === upcomingEvent.modelData.eventId ? 2 : 1 }
                            contentItem: RowLayout {
                                anchors.fill: parent; anchors.leftMargin: 8; anchors.rightMargin: 8; spacing: 8
                                Rectangle {
                                    id: upcomingEventStripe
                                    Layout.preferredWidth: 4; Layout.preferredHeight: 16; Layout.alignment: Qt.AlignVCenter; radius: 2; clip: true
                                    color: upcomingEvent.modelData.showAs === "tentative" || upcomingEvent.modelData.showAs === "outOfOffice" ? "transparent" : root.tintFor(upcomingEvent.modelData.showAs, upcomingEvent.modelData.tint)
                                    Repeater {
                                        model: upcomingEvent.modelData.showAs === "tentative" || upcomingEvent.modelData.showAs === "outOfOffice" ? 2 : 0
                                        delegate: Rectangle { required property int index; width: 2; height: 7; x: -1; y: index * 8; rotation: 35; color: root.tintFor(upcomingEvent.modelData.showAs, upcomingEvent.modelData.tint) }
                                    }
                                }
                                Text { text: root.localizeBackendText(upcomingEvent.modelData.title); color: root.theme.appText; font.pixelSize: 12; font.strikeout: upcomingEvent.modelData.cancelled; Layout.fillWidth: true; elide: Text.ElideRight }
                                Text { text: upcomingEvent.modelData.hour; color: root.theme.muted; font.pixelSize: 10 }
                            }
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            MouseArea {
                                anchors.fill: parent
                                acceptedButtons: Qt.RightButton
                                cursorShape: Qt.PointingHandCursor
                                onPressed: function(mouse) {
                                    const point = mapToItem(root, mouse.x, mouse.y)
                                    const topLeft = upcomingEvent.mapToItem(root, 0, 0); const bottomRight = upcomingEvent.mapToItem(root, upcomingEvent.width, upcomingEvent.height)
                                    root.openEventContext(upcomingEvent.modelData.title, upcomingEvent.modelData.key, point.x, point.y, topLeft.x, bottomRight.x, topLeft.y, true, upcomingEvent.modelData.eventId)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Popup {
        id: overflowPopup
        parent: root; width: Math.max(1, Math.min(480, root.width - 16)); height: Math.max(1, Math.min(560, root.height - 16, 56 + root.overflowEvents.length * 56 + Math.max(0, root.overflowEvents.length - 1) * 2)); modal: false; padding: 0
        closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
        enter: Transition {
            ParallelAnimation {
                NumberAnimation { property: "opacity"; from: 0; to: 1; duration: 150; easing.type: Easing.OutCubic }
                NumberAnimation { property: "scale"; from: 0.96; to: 1; duration: 170; easing.type: Easing.OutCubic }
            }
        }
        exit: Transition {
            ParallelAnimation {
                NumberAnimation { property: "opacity"; to: 0; duration: 100; easing.type: Easing.InCubic }
                NumberAnimation { property: "scale"; to: 0.98; duration: 100; easing.type: Easing.InCubic }
            }
        }
        background: Item {
            RectangularShadow {
                anchors.fill: popupSurface
                radius: 12
                blur: 32
                spread: -8
                offset: Qt.vector2d(0, 12)
                color: Qt.rgba(0, 0, 0, 0.35)
                cached: true
            }
            Rectangle {
                id: popupSurface
                anchors.fill: parent
                radius: 12; color: root.theme.calendarPopoverBackground; border.color: root.theme.line; border.width: 1; clip: false
                Rectangle {
                    width: 12; height: 12; rotation: 45
                    x: root.overflowOpensLeft ? parent.width - 6 : -6
                    y: Math.max(14, Math.min(parent.height - 18, root.overflowAnchorY - overflowPopup.y - 6))
                    color: root.theme.calendarPopoverBackground; border.color: root.theme.line
                }
            }
        }
        contentItem: ColumnLayout {
            spacing: 0
            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 48; color: "transparent"; border.width: 0
                Text { anchors.fill: parent; anchors.leftMargin: 16; anchors.rightMargin: 12; verticalAlignment: Text.AlignVCenter; text: Qt.locale(root.localeCode).toString(new Date(root.overflowDayKey + "T12:00:00Z"), "ddd, d MMM"); color: root.theme.appText; font.pixelSize: 16; font.weight: Font.DemiBold; elide: Text.ElideRight }
                Rectangle { anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom; height: 1; color: root.theme.line }
            }
            ListView {
                Layout.fillWidth: true; Layout.fillHeight: true; Layout.margins: 4; clip: true; spacing: 2; model: root.overflowEvents
                ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded; width: 6 }
                delegate: Button {
                    id: overflowEvent
                    required property var modelData
                    width: parent ? parent.width : overflowPopup.width - 8; height: 56; padding: 0; hoverEnabled: true
                    background: Rectangle { radius: 6; color: overflowEvent.hovered ? Qt.lighter(root.fillFor(overflowEvent.modelData.showAs, overflowEvent.modelData.tint), 1.08) : root.fillFor(overflowEvent.modelData.showAs, overflowEvent.modelData.tint); border.color: overflowEvent.hovered ? root.theme.line : "transparent"; border.width: 1 }
                    contentItem: RowLayout {
                        anchors.fill: parent; anchors.leftMargin: 12; anchors.rightMargin: 12; spacing: 10
                        Rectangle {
                            id: overflowStripe
                            Layout.preferredWidth: 4; Layout.preferredHeight: 40; Layout.alignment: Qt.AlignVCenter; radius: 2; clip: true
                            property bool patterned: overflowEvent.modelData.showAs === "tentative" || overflowEvent.modelData.showAs === "outOfOffice"
                            color: patterned ? "transparent" : root.tintFor(overflowEvent.modelData.showAs, overflowEvent.modelData.tint)
                            Repeater {
                                model: overflowStripe.patterned ? Math.ceil(overflowStripe.height / 8) : 0
                                delegate: Rectangle { required property int index; width: 2; height: 7; x: -1; y: index * 8; rotation: 35; color: root.tintFor(overflowEvent.modelData.showAs, overflowEvent.modelData.tint) }
                            }
                        }
                        ColumnLayout {
                            Layout.preferredWidth: 58; Layout.minimumWidth: 58; Layout.maximumWidth: 58; Layout.fillHeight: true; spacing: 1
                            Text { text: overflowEvent.modelData.allDay ? (root.catalog["calendar-screen.allDay"] || "Dia todo") : overflowEvent.modelData.hour; color: root.theme.muted; font.pixelSize: 12; Layout.fillWidth: true }
                            Text { text: root.eventDurationLabel(overflowEvent.modelData); color: root.theme.muted; font.pixelSize: 12; Layout.fillWidth: true }
                        }
                        Text { text: root.localizeBackendText(overflowEvent.modelData.title); color: root.theme.appText; font.pixelSize: 14; font.weight: Font.Medium; Layout.fillWidth: true; elide: Text.ElideRight; horizontalAlignment: Text.AlignLeft; Layout.alignment: Qt.AlignLeft | Qt.AlignVCenter; ToolTip.text: root.localizeBackendText(overflowEvent.modelData.title); ToolTip.visible: overflowEvent.hovered && truncated }
                        FluentIcon { visible: overflowEvent.modelData.repeatRule !== "none"; name: "ArrowRepeatAllRegular"; tone: "muted"; iconSize: 14; Layout.alignment: Qt.AlignVCenter }
                    }
                    onClicked: {
                        root.selectedEventTitle = modelData.title
                        root.selectedEventDate = root.overflowDayKey
                        root.selectedEventId = modelData.eventId
                        root.eventAnchorX = root.overflowAnchorX; root.eventAnchorLeftX = root.overflowAnchorX - 16; root.eventAnchorRightX = root.overflowAnchorX; root.eventAnchorY = root.overflowAnchorY - 8; root.eventAnchorInSidebar = false; root.hasEventAnchor = true
                        root.eventRequested(modelData.eventId, modelData.title, root.overflowDayKey)
                        overflowPopup.close()
                    }
                    HoverHandler { cursorShape: Qt.PointingHandCursor }
                }
            }
        }
    }

    Connections {
        target: root
        function onWidthChanged() { if (overflowPopup.visible) root.positionOverflowPopup() }
        function onHeightChanged() { if (overflowPopup.visible) root.positionOverflowPopup() }
    }
    Connections {
        target: overflowPopup
        function onWidthChanged() { if (overflowPopup.visible) root.positionOverflowPopup() }
        function onHeightChanged() { if (overflowPopup.visible) root.positionOverflowPopup() }
    }
}
