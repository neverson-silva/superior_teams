import QtQuick
import QtQuick.Controls
import QtQuick.Effects
import QtQuick.Layouts
import "../"

// Calendar presentation only. State and mocked meeting dialogs remain in Main.qml.
Item {
    id: root

    function openScheduleDialog() { scheduleDialog.openForNew() }

    required property var theme
    required property var catalog
    required property string localeCode
    required property var eventsModel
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
    property string contextMenuTitle: ""
    property string contextOccurrenceDate: ""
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
    signal eventRequested(string title, string occurrenceDate)
    signal dayRequested(var date)
    signal quickMeetingRequested(string title)
    signal meetingScheduled(string title, string hour, string people, int day, string date, string replaceTitle)
    signal actionRequested(string title, string action)
    signal conversationRequested(string conversationTitle)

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

    function openEventDetail(title, occurrenceDate) {
        let found = null
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (item.title === title) { found = item; break }
        }
        if (!found) return
        root.contextOccurrenceDate = occurrenceDate || root.eventDateFor(found)
        root.selectedEventTitle = found.title
        root.selectedEventDate = root.contextOccurrenceDate
        eventDetails.hostItem = root
        eventDetails.eventId = found.eventId || found.title
        eventDetails.seriesMasterId = found.seriesMasterId || ""
        eventDetails.cancelled = found.cancelled === true
        eventDetails.eventTitle = found.title
        eventDetails.eventTime = found.hour + " – " + root.eventEndTime(found.hour, found.durationMinutes)
        eventDetails.eventDate = Qt.locale(root.localeCode).toString(new Date(root.contextOccurrenceDate + "T12:00:00Z"), "ddd, d 'de' MMM 'de' yy")
        const names = (found.attendeeNames || found.people || "").split(found.attendeeNames ? "|" : ",").map(function(name) { return name.trim() }).filter(function(name) { return name.length > 0 })
        const attendeeResponses = (found.attendeeResponses || "").split("|")
        eventDetails.attendees = names.map(function(name, index) { return ({ name: name, email: "", attendeeType: "required", response: attendeeResponses[index] || (index === 0 ? "accepted" : "notResponded") }) })
        eventDetails.attendeesLoading = false
        eventDetails.attendeeIssue = ""
        eventDetails.participantsOpen = false
        eventDetails.chatTarget = found.chatTarget || ""
        eventDetails.joinUrl = found.joinUrl || ""
        eventDetails.location = found.location || (!found.cancelled && found.joinUrl ? (root.catalog["calendar.eventPopover.teamsMeeting"] || "Reuniões do Microsoft Teams") : (root.catalog["calendar.eventPopover.noLocation"] || "Local não informado"))
        eventDetails.description = found.description || ""
        eventDetails.organizerName = found.organizerName || "Neverson Bento"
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
    function openScheduleForEvent(title, copy, occurrenceDate) {
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (item.title !== title) continue
            const date = item.eventDate && item.eventDate.length ? item.eventDate : occurrenceDate || eventDateFor(item)
            scheduleDialog.openForEvent(copy ? item.title + " (cópia)" : item.title, date, item.hour, item.people, copy ? "" : item.title)
            return
        }
    }
    function removeEvent(title, occurrenceDate, series) {
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (item.title !== title) continue
            if (!series && item.repeatRule !== "none" && occurrenceDate) {
                const dateToken = "|" + occurrenceDate + "|"
                if ((item.excludedDates || "").indexOf(dateToken) < 0)
                    eventsModel.setProperty(i, "excludedDates", (item.excludedDates || "") + dateToken)
            } else eventsModel.remove(i)
            break
        }
    }
    function updateEventField(title, field, value) {
        for (let i = 0; i < eventsModel.count; ++i) {
            if (eventsModel.get(i).title === title) { eventsModel.setProperty(i, field, value); break }
        }
    }
    function contextIsRecurring() {
        const index = root.eventIndexForTitle(root.contextMenuTitle)
        return index >= 0 && eventsModel.get(index).repeatRule !== "none"
    }
    function openEventContext(title, occurrenceDate, x, y, leftX, rightX, topY, sidebarAnchor) {
        root.contextMenuTitle = title
        root.contextOccurrenceDate = occurrenceDate
        root.selectedEventTitle = title
        root.selectedEventDate = occurrenceDate
        root.eventAnchorX = x
        root.eventAnchorY = topY
        root.eventAnchorLeftX = leftX
        root.eventAnchorRightX = rightX
        root.eventAnchorInSidebar = sidebarAnchor === true
        root.hasEventAnchor = true
        eventDetails.close()
        const index = root.eventIndexForTitle(title)
        const item = index >= 0 ? eventsModel.get(index) : null
        if (!item) return
        eventContextMenu.eventTitle = item.title
        eventContextMenu.repeatRule = item.repeatRule || "none"
        eventContextMenu.showAs = item.showAs || "busy"
        eventContextMenu.category = item.category || ""
        eventContextMenu.isPrivate = item.isPrivate === true
        eventContextMenu.hasJoin = !!item.joinUrl
        eventContextMenu.openAt(x, y)
    }
    function updateEventResponse(title, response, comment, sendEmail, eventId) {
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (item.title === title || (eventId && item.eventId === eventId) || (eventId && item.seriesMasterId === eventId)) {
                eventsModel.setProperty(i, "response", response)
                eventsModel.setProperty(i, "responseComment", comment)
                eventsModel.setProperty(i, "sendEmail", sendEmail)
                break
            }
        }
    }

    ScheduleMeetingDialog {
        id: scheduleDialog
        theme: root.theme
        catalog: root.catalog
        onMeetingScheduled: function(title, hour, people, day, date, replaceTitle) {
            root.meetingScheduled(title, hour, people, day, date, replaceTitle)
        }
    }

    QuickMeetingDialog {
        id: quickMeetingDialog
        theme: root.theme
        catalog: root.catalog
        onStartRequested: function(title) { root.quickMeetingRequested(title) }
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
        onJoinRequested: function(title) { root.quickMeetingRequested(title); eventDetails.close() }
        onChatRequested: function(title, conversationTitle) { root.conversationRequested(conversationTitle); eventDetails.close() }
        onResponseRequested: function(title, response, comment, sendEmail, eventId) {
            root.updateEventResponse(title, response, comment, sendEmail, eventId)
            root.actionRequested(title, "response")
        }
        onMoreActionRequested: function(title, action) {
            if (action === "delete") { root.pendingDeleteTitle = title; deleteEventDialog.open() }
            else if (action === "edit") root.openScheduleForEvent(title, false)
            else if (action === "duplicate") root.openScheduleForEvent(title, true)
            else if (action === "transcript" || action === "attendance" || action === "participants") activityDialog.openFor(action, title)
            else root.actionRequested(title, action)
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
        onAccepted: { root.removeEvent(root.pendingDeleteTitle, root.contextOccurrenceDate, false); root.pendingDeleteTitle = "" }
        onRejected: root.pendingDeleteTitle = ""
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
        onPrintRequested: root.actionRequested(root.contextMenuTitle, "print")
        onOpenRequested: root.openEventDetail(root.contextMenuTitle, root.contextOccurrenceDate)
        onJoinRequested: root.quickMeetingRequested(root.contextMenuTitle)
        onForwardRequested: root.actionRequested(root.contextMenuTitle, "forward")
        onShowAsRequested: function(value) { root.updateEventField(root.contextMenuTitle, "showAs", value) }
        onCategorizeRequested: function(value) { root.updateEventField(root.contextMenuTitle, "category", value) }
        onPrivateRequested: function(value) { root.updateEventField(root.contextMenuTitle, "isPrivate", value) }
        onDuplicateRequested: root.openScheduleForEvent(root.contextMenuTitle, true, root.contextOccurrenceDate)
        onSaveIcsRequested: root.actionRequested(root.contextMenuTitle, "saveIcs")
        onDeleteRequested: function(series) {
            if (series) root.removeEvent(root.contextMenuTitle, root.contextOccurrenceDate, true)
            else { root.pendingDeleteTitle = root.contextMenuTitle; deleteEventDialog.open() }
        }
    }

    property string selectedDayKey: ""
    property string selectedEventTitle: ""
    property string selectedEventDate: ""
    property string overflowDayKey: ""
    property var overflowEvents: []
    property real overflowAnchorX: 0
    property real overflowAnchorY: 0
    property bool overflowOpensLeft: false
    property int miniMonthOffset: 0
    property int hoveredHour: -1
    property var currentDateTime: new Date()

    Timer {
        interval: 60000
        repeat: true
        running: true
        onTriggered: root.currentDateTime = new Date()
    }

    function dateKey(date) { return date.toISOString().slice(0, 10) }
    function selectedKey() {
        if (root.selectedDayKey.length) return root.selectedDayKey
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
        let count = 0
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (root.eventDateVisible(item.day, date, item.eventDate, item.repeatRule, item.excludedDates)) ++count
        }
        return count
    }
    function formatEventCount(count) { return Qt.locale(root.localeCode).toString(count) }
    function eventIndexForTitle(title) {
        for (let i = 0; i < eventsModel.count; ++i)
            if (eventsModel.get(i).title === title) return i
        return -1
    }
    function eventPositionOnDate(title, date) {
        let position = 0
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (root.eventDateVisible(item.day, date, item.eventDate, item.repeatRule, item.excludedDates)) {
                if (item.title === title) return position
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
        const result = []
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (root.eventDateVisible(item.day, date, item.eventDate, item.repeatRule, item.excludedDates)) result.push(item)
        }
        result.sort((a, b) => a.hour.localeCompare(b.hour) || a.title.localeCompare(b.title))
        return result
    }
    function miniMonthDayCount() {
        const now = new Date()
        const first = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth() + root.monthOffset + root.miniMonthOffset, 1, 12))
        const offset = (first.getUTCDay() - root.firstDayOfWeek + 7) % 7
        const days = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth() + 1, 0, 12)).getUTCDate()
        return Math.ceil((offset + days) / 7) * 7
    }
    function upcomingEvents() {
        const now = new Date()
        const found = []
        for (let i = 0; i < eventsModel.count; ++i) {
            const item = eventsModel.get(i)
            if (item.eventDate && item.eventDate.length) {
                const date = new Date(item.eventDate + "T12:00:00Z")
                const parts = item.hour.split(":")
                date.setUTCHours(Number(parts[0]), Number(parts[1]), 0, 0)
                if (date > now && (item.excludedDates || "").indexOf("|" + root.dateKey(date) + "|") < 0) found.push({ title: item.title, hour: item.hour, durationMinutes: item.durationMinutes, date: date, key: root.dateKey(date), people: item.people, tint: item.tint, showAs: item.showAs, repeatRule: item.repeatRule })
                continue
            }
            const parts = item.hour.split(":")
            for (let dayOffset = 0; dayOffset < 21; ++dayOffset) {
                const date = new Date(Date.UTC(now.getFullYear(), now.getMonth(), now.getDate() + dayOffset, Number(parts[0]), Number(parts[1])))
                const weekday = date.getUTCDay()
                const matches = item.repeatRule === "weekdays" ? weekday >= 1 && weekday <= 5 : weekday === (item.day + 1) % 7
                if (matches && date > now && (item.excludedDates || "").indexOf("|" + root.dateKey(date) + "|") < 0) found.push({ title: item.title, hour: item.hour, durationMinutes: item.durationMinutes, date: date, key: root.dateKey(date), people: item.people, tint: item.tint, showAs: item.showAs, repeatRule: item.repeatRule })
            }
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
                onClicked: scheduleDialog.open()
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
                        id: weekScroller
                        Layout.fillWidth: true; Layout.fillHeight: true; clip: true
                        contentWidth: width; contentHeight: 24 * 96
                        boundsBehavior: Flickable.StopAtBounds
                        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
                        Row {
                            width: parent.width; height: 24 * 96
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
                                    width: (weekScroller.width - 56) / (root.view === "Dia" ? 1 : 7); height: 24 * 96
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
                                            required property string excludedDates
                                            property int startMinute: Number(hour.slice(0, 2)) * 60 + Number(hour.slice(3, 5))
                                            property var shownDate: root.eventDateForColumn(weekDayColumn.columnDay)
                                            property string shownDateKey: root.dateKey(shownDate)
                                            property bool occursOnDate: excludedDates.indexOf("|" + shownDateKey + "|") < 0 && (eventDate.length ? shownDateKey === eventDate : repeatRule === "weekdays" ? shownDate.getUTCDay() >= 1 && shownDate.getUTCDay() <= 5 : shownDate.getUTCDay() === (day + 1) % 7)
                                            visible: !allDay && occursOnDate
                                            x: 3; y: startMinute / 60 * 96 + 2; z: 2; width: Math.max(0, weekDayColumn.width - 6); height: Math.max(20, durationMinutes / 60 * 96 - 4); radius: 6
                                            color: hovered ? Qt.lighter(root.fillFor(showAs, tint), 1.1) : root.fillFor(showAs, tint); border.color: root.selectedEventTitle === title && root.selectedEventDate === shownDateKey ? root.theme.brandBright : hovered ? Qt.alpha(root.theme.brandBright, .65) : root.theme.line; border.width: root.selectedEventTitle === title && root.selectedEventDate === shownDateKey ? 2 : 1
                                            opacity: 1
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
                                                Text { text: title; color: root.theme.appText; font.pixelSize: 12; font.bold: true; elide: Text.ElideRight; width: parent.width; height: Math.min(16, parent.parent.height - 8) }
                                                Text { visible: parent.parent.height >= 36; text: hour + " – " + root.eventEndTime(hour, durationMinutes) + (repeatRule !== "none" ? " · Série" : ""); color: root.theme.muted; font.pixelSize: 10; elide: Text.ElideRight; width: parent.width }
                                            }
                                            property bool hovered: eventMouse.containsMouse
                                            MouseArea {
                                                id: eventMouse; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor
                                                onClicked: if (mouse.button === Qt.LeftButton) { root.selectedEventTitle = title; root.selectedEventDate = root.dateKey(root.eventDateForColumn(weekDayColumn.columnDay)); const anchorTopLeft = eventMouse.mapToItem(root, 0, 0); const anchorBottomRight = eventMouse.mapToItem(root, eventMouse.width, eventMouse.height); root.eventAnchorX = anchorTopLeft.x; root.eventAnchorLeftX = anchorTopLeft.x; root.eventAnchorRightX = anchorBottomRight.x; root.eventAnchorY = anchorTopLeft.y; root.eventAnchorInSidebar = false; root.hasEventAnchor = true; root.eventRequested(title, root.dateKey(root.eventDateForColumn(weekDayColumn.columnDay))) }
                                                onDoubleClicked: root.openEventDetail(title, root.dateKey(root.eventDateForColumn(weekDayColumn.columnDay)))
                                                acceptedButtons: Qt.LeftButton | Qt.RightButton
                                                onPressed: function(mouse) {
                                                    if (mouse.button === Qt.RightButton) {
                                                        const point = eventMouse.mapToItem(root, mouse.x, mouse.y)
                                                        const topLeft = eventMouse.mapToItem(root, 0, 0); const bottomRight = eventMouse.mapToItem(root, eventMouse.width, eventMouse.height)
                                                        root.openEventContext(title, root.dateKey(root.eventDateForColumn(weekDayColumn.columnDay)), point.x, point.y, topLeft.x, bottomRight.x, topLeft.y)
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            Rectangle {
                                property int todayColumn: root.view === "Dia" ? 0 : Math.floor((root.currentDateTime.getDay() - root.firstDayOfWeek + 7) % 7)
                                property var todayDate: new Date(Date.UTC(root.currentDateTime.getFullYear(), root.currentDateTime.getMonth(), root.currentDateTime.getDate(), 12))
                                visible: root.currentDateTime.getHours() < 24 && root.dateKey(root.eventDateForColumn(todayColumn)) === root.dateKey(todayDate)
                                x: 56 + todayColumn * ((weekScroller.width - 56) / (root.view === "Dia" ? 1 : 7))
                                y: (root.currentDateTime.getHours() * 60 + root.currentDateTime.getMinutes()) / 60 * 96
                                width: (weekScroller.width - 56) / (root.view === "Dia" ? 1 : 7)
                                height: 2
                                color: root.theme.brandBright
                                z: 5
                                Rectangle { x: -4; y: -3; width: 8; height: 8; radius: 4; color: parent.color }
                            }
                        }
                        Component.onCompleted: {
                            const now = new Date()
                            contentY = Math.max(0, ((now.getHours() * 60 + now.getMinutes() - 60) / 60) * 96)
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
                            property int count: root.eventCountFor(dayDate)
                            property int visibleEventCapacity: count <= Math.floor((height - 30) / 34)
                                ? count : Math.max(0, Math.floor((height - 50) / 34))
                            Layout.fillWidth: true; Layout.fillHeight: true; clip: true
                                    color: key === root.selectedKey() ? root.theme.surface2 : root.theme.surface1
                            border.color: root.theme.line; border.width: .5
                            Column {
                                anchors.fill: parent; anchors.leftMargin: 4; anchors.rightMargin: 4; anchors.topMargin: 0; anchors.bottomMargin: 4; spacing: 2
                                Button {
                                    id: monthDayButton
                                    width: parent.width; height: 24; padding: 4; hoverEnabled: true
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
                                    model: root.eventsModel
                                    delegate: Rectangle {
                                        id: monthEventBlock
                                        required property int day
                                        required property string hour
                                        required property string title
                                        required property string eventDate
                                        required property color tint
                                        required property string repeatRule
                                        required property string showAs
                                        required property int durationMinutes
                                        required property bool allDay
                                        required property string excludedDates
                                        visible: root.eventDateVisible(day, dayDate, eventDate, repeatRule, excludedDates) && root.eventPositionOnDate(title, dayDate) < monthDayCell.visibleEventCapacity
                                        width: parent.width; height: visible ? 32 : 0; radius: 4
                                        color: hovered ? Qt.lighter(root.fillFor(showAs, tint), 1.1) : root.fillFor(showAs, tint); border.color: root.selectedEventTitle === title && root.selectedEventDate === root.dateKey(dayDate) ? root.theme.brandBright : hovered ? root.theme.brandBright : root.theme.line; border.width: root.selectedEventTitle === title && root.selectedEventDate === root.dateKey(dayDate) ? 1.5 : .5
                                        RowLayout {
                                            anchors.fill: parent; anchors.leftMargin: 8; anchors.rightMargin: 8; spacing: 4
                                            Text { text: allDay ? (root.catalog["calendar-screen.allDay"] || "Dia todo") : hour; color: root.theme.muted; font.pixelSize: 12; font.weight: Font.Medium }
                                            Text { visible: repeatRule !== "none"; text: "↻"; color: root.theme.muted; font.pixelSize: 12 }
                                            Text { Layout.fillWidth: true; text: title; color: root.theme.appText; font.pixelSize: 12; elide: Text.ElideRight }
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
                                            onClicked: function(mouse) { if (mouse.button === Qt.LeftButton) { root.selectedEventTitle = title; root.selectedEventDate = root.dateKey(dayDate); const anchorTopLeft = monthEventMouse.mapToItem(root, 0, 0); const anchorBottomRight = monthEventMouse.mapToItem(root, monthEventMouse.width, monthEventMouse.height); root.eventAnchorX = anchorTopLeft.x; root.eventAnchorLeftX = anchorTopLeft.x; root.eventAnchorRightX = anchorBottomRight.x; root.eventAnchorY = anchorTopLeft.y; root.eventAnchorInSidebar = false; root.hasEventAnchor = true; root.eventRequested(title, root.dateKey(dayDate)) } }
                                            onPressed: function(mouse) { if (mouse.button === Qt.RightButton) { const point = monthEventMouse.mapToItem(root, mouse.x, mouse.y); const topLeft = monthEventMouse.mapToItem(root, 0, 0); const bottomRight = monthEventMouse.mapToItem(root, monthEventMouse.width, monthEventMouse.height); root.openEventContext(title, root.dateKey(dayDate), point.x, point.y, topLeft.x, bottomRight.x, topLeft.y) } }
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
                        Text { Layout.fillWidth: true; text: Qt.locale(root.localeCode).toString(new Date(new Date().getFullYear(), new Date().getMonth() + root.monthOffset + root.miniMonthOffset, 1), "MMMM 'de' yyyy"); color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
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
                                    const today = new Date(); const first = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth() + root.monthOffset + root.miniMonthOffset, 1, 12));
                                    const start = (first.getUTCDay() - root.firstDayOfWeek + 7) % 7;
                                    return new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth(), 1 - start + index, 12));
                                }
                                Layout.fillWidth: true; Layout.preferredHeight: 25; padding: 0; hoverEnabled: true
                                onClicked: { root.selectedDayKey = root.dateKey(date); root.dayRequested(date) }
                                background: Rectangle { radius: 13; color: root.dateKey(parent.date) === root.selectedKey() ? root.theme.surface3 : parent.hovered ? root.theme.surface3 : "transparent" }
                                contentItem: Text { text: String(parent.date.getUTCDate()); color: root.dateKey(parent.date) === root.selectedKey() ? root.theme.brandBright : parent.date.getUTCMonth() === new Date().getUTCMonth() + root.monthOffset + root.miniMonthOffset ? root.theme.appText : root.theme.muted; font.pixelSize: 10; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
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
                                const anchorTopLeft = agendaEvent.mapToItem(root, 0, 0)
                                root.eventAnchorX = anchorTopLeft.x; root.eventAnchorLeftX = anchorTopLeft.x; root.eventAnchorRightX = anchorTopLeft.x + agendaEvent.width; root.eventAnchorY = anchorTopLeft.y; root.hasEventAnchor = true
                                root.eventAnchorInSidebar = true
                                root.eventRequested(modelData.title, root.dateKey(root.selectedDate()))
                            }
                            background: Rectangle { radius: 8; color: agendaEvent.hovered ? Qt.lighter(root.fillFor(agendaEvent.modelData.showAs, agendaEvent.modelData.tint), 1.1) : root.fillFor(agendaEvent.modelData.showAs, agendaEvent.modelData.tint); border.color: root.selectedEventTitle === agendaEvent.modelData.title && root.selectedEventDate === root.dateKey(root.selectedDate()) ? root.theme.brandBright : root.theme.line; border.width: root.selectedEventTitle === agendaEvent.modelData.title && root.selectedEventDate === root.dateKey(root.selectedDate()) ? 2 : 1 }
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
                                    Text { text: agendaEvent.modelData.title; width: parent.width; color: root.theme.appText; font.pixelSize: 12; font.bold: true; elide: Text.ElideRight }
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
                                    root.openEventContext(agendaEvent.modelData.title, root.dateKey(root.selectedDate()), point.x, point.y, topLeft.x, bottomRight.x, topLeft.y, true)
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
                                root.dayRequested(date)
                                const anchorTopLeft = upcomingEvent.mapToItem(root, 0, 0)
                                root.eventAnchorX = anchorTopLeft.x; root.eventAnchorLeftX = anchorTopLeft.x; root.eventAnchorRightX = anchorTopLeft.x + upcomingEvent.width; root.eventAnchorY = anchorTopLeft.y; root.hasEventAnchor = true
                                root.eventAnchorInSidebar = true
                                root.eventRequested(modelData.title, modelData.key)
                            }
                            background: Rectangle { radius: 6; color: upcomingEvent.hovered ? Qt.lighter(root.fillFor(upcomingEvent.modelData.showAs, upcomingEvent.modelData.tint), 1.1) : root.fillFor(upcomingEvent.modelData.showAs, upcomingEvent.modelData.tint); border.color: root.selectedEventTitle === upcomingEvent.modelData.title && root.selectedEventDate === upcomingEvent.modelData.key ? root.theme.brandBright : root.theme.line; border.width: root.selectedEventTitle === upcomingEvent.modelData.title && root.selectedEventDate === upcomingEvent.modelData.key ? 2 : 1 }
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
                                Text { text: upcomingEvent.modelData.title; color: root.theme.appText; font.pixelSize: 12; Layout.fillWidth: true; elide: Text.ElideRight }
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
                                    root.openEventContext(upcomingEvent.modelData.title, upcomingEvent.modelData.key, point.x, point.y, topLeft.x, bottomRight.x, topLeft.y, true)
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
                        Text { text: overflowEvent.modelData.title; color: root.theme.appText; font.pixelSize: 14; font.weight: Font.Medium; Layout.fillWidth: true; elide: Text.ElideRight; horizontalAlignment: Text.AlignLeft; Layout.alignment: Qt.AlignLeft | Qt.AlignVCenter; ToolTip.text: overflowEvent.modelData.title; ToolTip.visible: overflowEvent.hovered && truncated }
                        FluentIcon { visible: overflowEvent.modelData.repeatRule !== "none"; name: "ArrowRepeatAllRegular"; tone: "muted"; iconSize: 14; Layout.alignment: Qt.AlignVCenter }
                    }
                    onClicked: {
                        root.selectedEventTitle = modelData.title
                        root.selectedEventDate = root.overflowDayKey
                        root.eventAnchorX = root.overflowAnchorX; root.eventAnchorLeftX = root.overflowAnchorX - 16; root.eventAnchorRightX = root.overflowAnchorX; root.eventAnchorY = root.overflowAnchorY - 8; root.eventAnchorInSidebar = false; root.hasEventAnchor = true
                        root.eventRequested(modelData.title, root.overflowDayKey)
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
