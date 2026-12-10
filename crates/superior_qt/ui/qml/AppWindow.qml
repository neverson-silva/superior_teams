import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import QtCore
import QtQuick.Window
import Superior.Teams.Backend 1.0
import "meeting"
import "auth"
import "chat"
import "i18n"
import "i18n/BackendIssue.js" as BackendIssue
import "teams"
import "settings"
import "calendar"
import "search"
import "navigation"
import "chat/ChatListMockData.js" as ChatListMockData
import "chat/ChatSectionProjection.js" as ChatSectionProjection
import "windowing"

ApplicationWindow {
    id: window
    font.family: Qt.application.font.family
    flags: windowChrome.windowFlags
    // The main native window is prepared at its restored geometry while the
    // compact splash is shown in its own native window.
    width: uiSettings.windowGeometrySaved ? uiSettings.windowWidth : 1440
    height: uiSettings.windowGeometrySaved ? uiSettings.windowHeight : 900
    minimumWidth: 960
    minimumHeight: 640
    x: uiSettings.windowGeometrySaved ? uiSettings.windowX : Screen.virtualX + Math.round((Screen.width - width) / 2)
    y: uiSettings.windowGeometrySaved ? uiSettings.windowY : Screen.virtualY + Math.round((Screen.height - height) / 2)
    visibility: uiSettings.windowGeometrySaved && uiSettings.windowMaximized ? Window.Maximized : Window.Windowed
    visible: true
    title: windowChrome.windowTitle
    property string macTitleBarDoubleClickAction: "maximize"
    // The first QML row occupies the expanded client area. The content below
    // follows it in the same layout, without a second native titlebar inset.
    topPadding: 0
    color: windowChrome.isMacOS ? "transparent" : palette.window
    property alias composer: messageComposer.textInput
    property string themeChoice: "dark"
    property var prejoinWindow: null
    property var liveMeeting: null
    property bool dark: themeChoice === "system" ? Qt.styleHints.colorScheme !== Qt.Light : themeChoice === "dark" || themeChoice === "highContrast"
    property bool startupComplete: true
    property string page: "Chat"
    property var calendarCategories: []
    property var loadedCalendarPage: null
    property string quickMeetingLink: ""
    property string quickMeetingIssue: ""
    property string pendingCalendarSearchEventId: ""
    property string selectedChat: ""
    property string backendSelectedChatId: ""
    property string positionedMessageChatId: ""
    property bool messageListOlderPageArmed: false
    property bool messageListNewerPageArmed: false
    property bool messageWindowHasNewer: false
    property bool messageWindowHasOlder: false
    readonly property int maxMaterializedChatMessages: 500
    property string pendingInitialMessageScrollChatId: ""
    property string pendingQuotedMessageId: ""
    property string pendingQuotedMessageChatId: ""
    property string pendingQuotedMessageCursorId: ""
    property real chatListWidth: 353
    property real callsPaneReservation: 0
    property real resizeStartWidth: 353
    property real resizeStartGlobalX: 0
    property string contextChatTitle: ""
    property real contextMenuX: 0
    property real contextMenuY: 0
    property string selectedTeamName: "Devs Sem Líderes"
    property string selectedTeamDescription: "Produto, engenharia e ideias"
    property string selectedTab: "chat"
    property string selectedTeamChannel: "Geral"
    property string teamChannelView: "messages"
    property string conversationSearchTerm: ""
    property bool pinnedMessageVisible: true
    property int pinnedMessageIndex: 5
    property int messageActionIndex: -1
    property int editMessageIndex: -1
    property int deleteMessageIndex: -1
    property int forwardMessageIndex: -1
    property string activeTeamPostId: ""
    property string activeTeamTagId: ""
    property string conversationIssue: ""
    property bool addChatSiteOpen: false
    property string pendingRemoveSite: ""
    property bool formattingOpen: false
    property bool emojiPickerOpen: false
    property bool importantDraft: false
    readonly property bool messageSending: AppBackend.messageSending
    property var pendingSendContexts: ({})
    property int composerContextRevision: 0
    property string pendingAttachmentName: ""
    property string pendingAttachmentPath: ""
    property string pendingAttachmentKind: ""
    property string conversationSearchSender: ""
    property bool conversationSearchAttachments: false
    property bool conversationSearchMentions: false
    property string pendingMentionChatTitle: ""
    property string conversationSearchAfter: ""
    property string conversationSearchBefore: ""
    property string chatFilter: "chats"
    property var chatProfiles: ({})
    property var chatCustomAvatars: ({})
    property var requestedGroupAvatarChats: ({})
    property var chatSectionsCollapsed: ({})
    readonly property string currentUserId: {
        let profile = {}
        try { profile = JSON.parse(AppBackend.profileJson || "{}") } catch (error) {}
        return String(profile.id || "").trim()
    }
    readonly property string normalizedCurrentUserId: currentUserId.replace(/^8:orgid:/i, "").toLowerCase()
    function chatProfileForUser(userId) {
        const normalized = String(userId || "").replace(/^8:orgid:/i, "").trim().toLowerCase()
        if (!normalized) return null
        if (chatProfiles[normalized]) return chatProfiles[normalized]
        const ids = Object.keys(chatProfiles || ({}))
        for (let index = 0; index < ids.length; index++) {
            const value = chatProfiles[ids[index]]
            const id = String(value && value.id || ids[index]).replace(/^8:orgid:/i, "").trim().toLowerCase()
            if (id === normalized) return value
        }
        return null
    }
    readonly property var currentUserChatProfile: {
        if (!currentUserId) return null
        const profile = chatProfileForUser(currentUserId) || ({})
        let account = {}
        try { account = JSON.parse(AppBackend.profileJson || "{}") } catch (error) {}
        return Object.assign({}, profile, {
            id: normalizedCurrentUserId,
            displayName: profile.displayName || account.displayName || account.userPrincipalName || account.mail || "",
            initials: profile.initials || currentUserInitials,
            photo: AppBackend.currentUserPhoto || profile.photo || ""
        })
    }
    readonly property string currentUserPresence: String(currentUserChatProfile && currentUserChatProfile.presence || "unknown")
    readonly property string currentUserPhoto: String(AppBackend.currentUserPhoto || "")
    readonly property string currentUserInitials: {
        let profile = {}
        try { profile = JSON.parse(AppBackend.profileJson || "{}") } catch (error) {}
        const name = String(profile.displayName || profile.userPrincipalName || profile.mail || "?").trim()
        const parts = name.split(/\s+/).filter(Boolean)
        return parts.length > 1 ? (parts[0][0] + parts[parts.length - 1][0]).toUpperCase()
            : (parts[0] || "?").slice(0, 2).toUpperCase()
    }
    property alias searchText: appTopBar.searchText
    property string globalSearchCategory: "all"
    property string flyoutSearchCategory: "messages"
    property string globalSearchSender: ""
    property string globalSearchAfter: ""
    property string globalSearchBefore: ""
    property string selectedDirectoryPerson: ""
    property string draft: ""
    property bool showProfile: false
    property bool showMeeting: false
    property string activeMeetingRequestKind: ""
    property string activeMeetingRequestId: ""
    property string serviceNotice: ""
    property string settingsFeedback: ""
    property string localeChoice: uiSettings.localeChoice
    property bool showChatPreviews: uiSettings.showChatPreviews
    property var messageHistory: ({})
    property var clearedChatHistory: ({})
    property var pinnedMessageHistory: ({})
    property var detachedChatWindows: ({})
    property var activeUserProfile: null
    property string activeUserProfileView: "overview"
    property string activeUserProfileIssue: ""
    property bool activeUserProfileLoading: false
    property var collapsedTeamNames: ({})
    property int calendarOffset: 0
    readonly property string calendarTodayKey: AppBackend.calendarTodayKey.length ? AppBackend.calendarTodayKey : Qt.formatDate(new Date(), "yyyy-MM-dd")
    property int calendarDayOffset: (calendarTodayDate().getUTCDay() - calendarFirstDay() + 7) % 7
    property int calendarMonthOffset: 0
    property alias calendarView: uiSettings.calendarView
    property color canvas: designTheme.appBg
    property color panel: designTheme.chatList
    property color raised: designTheme.surface2
    property color stroke: designTheme.line
    property color ink: designTheme.appText
    property color secondary: designTheme.muted
    property color brand: designTheme.brand
    property color brandBright: designTheme.brandBright
    property color outgoing: designTheme.messageOutgoing
    Behavior on callsPaneReservation {
        NumberAnimation {
            duration: 300
            easing.type: Easing.BezierSpline
            easing.bezierCurve: [0.42, 0, 0.58, 1, 1, 1]
        }
    }
    function openCallsPane() {
        callsPaneReservation = width > 1250 ? callsSidebar.width : 0
        callsSidebar.open()
    }
    Settings {
        id: uiSettings
        category: "SuperiorTeams"
        property string themeChoice: ""
        property bool darkTheme: true
        property string localeChoice: "Sistema"
        property bool showChatPreviews: true
        property real chatListWidth: 353
        property string calendarView: "Semana"
        property bool windowGeometrySaved: false
        property int windowX: 0
        property int windowY: 0
        property int windowWidth: 1440
        property int windowHeight: 900
        property bool windowMaximized: true
        property string windowScreen: ""
    }
    property bool windowStatePersistenceReady: false
    Theme { id: designTheme; dark: window.dark; variant: window.themeChoice }
    FontLoader { id: fluentIconFont; source: "assets/fluent/FluentSystemIcons-Resizable.ttf" }
    MessageCatalog { id: messageCatalog }
    WindowChromePolicy { id: windowChrome }
    WindowResizeHandles {
        hostWindow: window
        active: windowChrome.needsResizeHandles && window.startupComplete
    }
    onThemeChoiceChanged: {
        uiSettings.themeChoice = themeChoice
        if (themeChoice === "dark" || themeChoice === "light") uiSettings.darkTheme = themeChoice === "dark"
    }
    onSelectedChatChanged: {
        refreshChatMembers(selectedChat, backendSelectedChatId)
        messageComposer.clearOutgoingMentions()
    }
    Component.onCompleted: {
        windowStatePersistenceReady = true
        chatListWidth = Math.max(280, Math.min(500, uiSettings.chatListWidth))
        refreshChatMembers(selectedChat)
        const savedTheme = uiSettings.themeChoice
        themeChoice = ["dark", "light", "classic", "highContrast", "system"].includes(savedTheme)
            ? savedTheme
            : uiSettings.darkTheme ? "dark" : "light"
        uiSettings.themeChoice = themeChoice
        applyBackendChatSections()
        applyBackendConversations()
        applyBackendMessages()
        // Startup may hydrate the calendar while the splash screen is still
        // active, before this window's Connections are created. Read the
        // already-populated backend property so the event ListModel is ready
        // on the first visit to Calendar.
        applyCalendarEvents()
        syncChatProfiles()
    }
    function syncChatProfiles() {
        try {
            const nextProfiles = JSON.parse(AppBackend.chatProfilesJson || "{}")
            if (AppBackend.authState !== 2) {
                chatProfiles = ({})
            } else {
                mergeChatProfileUpdates(nextProfiles)
            }
        }
        catch (error) { chatProfiles = ({}) }
        syncChatPresence()
    }
    function mergeChatProfileUpdates(updates) {
        const incomingProfiles = updates || ({})
        const merged = Object.assign({}, chatProfiles, incomingProfiles)
        for (const userId of Object.keys(incomingProfiles)) {
            const previous = chatProfiles[userId]
            const incoming = incomingProfiles[userId] || ({})
            if (!previous) continue
            const preserved = ({})
            if ((!incoming.photo || !String(incoming.photo).length)
                && previous.photo && String(previous.photo).length)
                preserved.photo = previous.photo
            if (incoming.presence === "unknown"
                && previous.presence && previous.presence !== "unknown")
                preserved.presence = previous.presence
            if (Object.keys(preserved).length)
                merged[userId] = Object.assign({}, merged[userId], preserved)
        }
        const ownId = normalizedCurrentUserId
        if (ownId) {
            let account = {}
            try { account = JSON.parse(AppBackend.profileJson || "{}") } catch (error) {}
            const displayName = String(account.displayName || account.userPrincipalName || account.mail || "").trim()
            const parts = displayName.split(/\s+/).filter(Boolean)
            const initials = parts.length > 1
                ? (parts[0][0] + parts[parts.length - 1][0]).toUpperCase()
                : (parts[0] || "?").slice(0, 2).toUpperCase()
            const previous = merged[ownId] || ({})
            merged[ownId] = Object.assign({}, previous, {
                id: ownId,
                displayName: previous.displayName || displayName,
                initials: previous.initials || initials,
                photo: String(AppBackend.currentUserPhoto || previous.photo || "")
            })
        }
        chatProfiles = merged
    }
    function syncChatPresence() {
        if (AppBackend.authState !== 2) return
        try {
            const updates = JSON.parse(AppBackend.chatPresenceUpdatesJson || "{}")
            const nextProfiles = Object.assign({}, chatProfiles)
            for (const userId of Object.keys(updates)) {
                if (!nextProfiles[userId]) continue
                nextProfiles[userId] = Object.assign({}, nextProfiles[userId], updates[userId])
            }
            chatProfiles = nextProfiles
        }
        catch (error) { }
    }
    Connections {
        target: AppBackend
        function onConversationsJsonChanged() { window.applyBackendConversations() }
        function onChatSectionsJsonChanged() { window.applyBackendChatSections() }
        function onChatSectionsIssueChanged() {
            if (!AppBackend.chatSectionsIssue.length) return
            window.applyBackendChatSections()
            window.serviceNotice = window.localizeBackendIssue(AppBackend.chatSectionsIssue)
            serviceInfo.open()
        }
        function onChatCustomAvatarsJsonChanged() { try { window.chatCustomAvatars = JSON.parse(AppBackend.chatCustomAvatarsJson || "{}") } catch (error) { window.chatCustomAvatars = ({}) } }
        function onChatAvatarMembersJsonChanged() { window.applyChatAvatarMembers() }
        function onChatSyncUpdatesJsonChanged() { window.applyBackendChatSyncUpdates() }
        function onChatUnreadStatesJsonChanged() { window.applyBackendUnreadStates() }
        function onChatProfilesJsonChanged() { window.syncChatProfiles() }
        function onCurrentUserPhotoChanged() { window.syncChatProfiles() }
        function onProfileJsonChanged() { window.syncChatProfiles() }
        function onChatPresenceUpdatesJsonChanged() { window.syncChatPresence() }
        function onChatUserProfileJsonChanged() { window.applyChatUserProfile() }
        function onChatUserProfileIssueChanged() {
            if (!window.activeUserProfile) return
            const issue = String(AppBackend.chatUserProfileIssue || "")
            window.activeUserProfileIssue = issue ? window.localizeBackendIssue(issue) : ""
            if (issue.length) window.activeUserProfileLoading = false
        }
        function onAuthStateChanged() {
            window.syncChatProfiles()
            if (AppBackend.authState !== 2) {
                window.activeUserProfile = null
                window.activeUserProfileIssue = ""
                window.activeUserProfileLoading = false
                if (userProfileDialog.visible) userProfileDialog.close()
            }
            if (window.searchText.trim().length >= 2) window.refreshSearchIndex()
            // A calendar refresh is skipped when its page opens before the
            // saved Teams session is ready. Retry the selected range as soon
            // as authentication completes so the page cannot stay empty.
            if (AppBackend.authState === 2 && window.page === "Calendário")
                Qt.callLater(() => window.refreshCalendar(false))
        }
        function onNextConversationsJsonChanged() { window.appendBackendConversations() }
        function onMessagesJsonChanged() { window.applyBackendMessages() }
        function onOlderMessagesJsonChanged() { window.applyOlderBackendMessages() }
        function onNewerMessagesJsonChanged() { window.applyNewerBackendMessages() }
        function onLoadingOlderMessagesChanged() {
            if (!AppBackend.loadingOlderMessages) {
                window.messageWindowHasOlder = AppBackend.hasMoreOlderMessages
                Qt.callLater(() => window.continueQuotedMessageNavigation())
            }
        }
        function onLoadingNewerMessagesChanged() {
            if (!AppBackend.loadingNewerMessages) Qt.callLater(() => window.requestNewerMessagesIfNeeded())
        }
        function onChatMembersJsonChanged() { window.applyBackendChatMembers() }
        function onMessageIssueChanged() { window.conversationIssue = window.localizeBackendIssue(AppBackend.messageIssue) }
        function onMessageSendResultJsonChanged() { window.reconcileOptimisticMessage(AppBackend.messageSendResultJson) }
        function onCalendarEventsJsonChanged() { window.applyCalendarEvents() }
        function onCalendarSearchJsonChanged() { window.applyCalendarSearchResults() }
        function onCalendarCategoriesJsonChanged() { try { window.calendarCategories = JSON.parse(AppBackend.calendarCategoriesJson || "[]") } catch (error) { window.calendarCategories = [] } }
        function onCalendarActivityJsonChanged() {
            if (window.loadedCalendarPage)
                window.loadedCalendarPage.applyCalendarActivity(AppBackend.calendarActivityJson)
        }
        function onCalendarAttendeesJsonChanged() {
            if (window.loadedCalendarPage)
                window.loadedCalendarPage.applyCalendarAttendees(AppBackend.calendarAttendeesJson)
        }
        function onCalendarIssueChanged() {
            if (AppBackend.calendarIssue) {
                window.serviceNotice = window.localizeBackendIssue(AppBackend.calendarIssue)
                serviceInfo.open()
            }
        }
        function onCalendarActionRevisionChanged() { Qt.callLater(() => window.refreshCalendar(true)) }
        function onCalendarTodayKeyChanged() { if (window.page === "Calendário") Qt.callLater(() => window.refreshCalendar(false)) }
        function onMeetingResultJsonChanged() { window.applyMeetingCreationResult() }
        function onMeetingIssueChanged() { window.applyMeetingCreationResult() }
    }

    Timer {
        id: initialMessageScrollTimer
        interval: 350
        repeat: false
        onTriggered: {
            const selectedId = window.pendingInitialMessageScrollChatId
            if (!selectedId || selectedId !== window.backendSelectedChatId) return
            messageList.contentY = Math.max(0, messageList.contentHeight - messageList.height)
            window.positionedMessageChatId = selectedId
            window.pendingInitialMessageScrollChatId = ""
        }
    }
    Timer {
        interval: 160
        repeat: true
        running: window.pendingMentionChatTitle.length > 0
        onTriggered: window.resolveMentionConversation()
    }
    function applyCalendarEvents() {
        let rows = []
        try { rows = JSON.parse(AppBackend.calendarEventsJson || "[]") } catch (error) { rows = [] }
        events.clear()
        for (const event of rows) {
            const start = new Date(event.accountStartsAt ? event.accountStartsAt + "Z" : event.startsAt)
            const end = new Date(event.accountEndsAt ? event.accountEndsAt + "Z" : event.endsAt)
            if (isNaN(start.getTime()) || isNaN(end.getTime())) continue
            const pad = value => String(value).padStart(2, "0")
            const date = start.getUTCFullYear() + "-" + pad(start.getUTCMonth() + 1) + "-" + pad(start.getUTCDate())
            events.append({
                eventId: event.id, seriesMasterId: event.seriesMasterId || "", title: event.title,
                startsAt: event.startsAt, endsAt: event.endsAt,
                accountStartsAt: event.accountStartsAt || event.startsAt, accountEndsAt: event.accountEndsAt || event.endsAt,
                eventEndDate: (event.accountEndsAt || event.endsAt).slice(0, 10),
                endHour: pad(end.getUTCHours()) + ":" + pad(end.getUTCMinutes()),
                hour: pad(start.getUTCHours()) + ":" + pad(start.getUTCMinutes()),
                durationMinutes: Math.max(0, Math.round((new Date(event.endsAt).getTime() - new Date(event.startsAt).getTime()) / 60000)),
                reminderMinutesBeforeStart: event.reminderMinutesBeforeStart === undefined || event.reminderMinutesBeforeStart === null ? -1 : Number(event.reminderMinutesBeforeStart),
                eventDate: date, day: start.getUTCDay(), repeatRule: event.isRecurring ? "series" : "none", excludedDates: "",
                allDay: event.allDay === true, cancelled: event.cancelled === true,
                isOrganizer: event.isOrganizer === true, organizerName: event.organizerName || "",
                showAs: event.showAs || "unknown", category: (event.categories || []).join(", "), categoriesJson: JSON.stringify(event.categories || []),
                isPrivate: ["private", "confidential"].includes(event.sensitivity), sensitivity: event.sensitivity || "normal",
                response: event.response || "none", description: event.description || "",
                joinUrl: event.joinUrl || "", location: event.location || "", people: event.location || "",
                chatTarget: event.threadId || "", tint: event.showAs === "outOfOffice" ? "#d22cae" : "#7772b4",
                attendeeNames: "", attendeeResponses: ""
            })
        }
        if (pendingCalendarSearchEventId.length) {
            for (let index = 0; index < events.count; ++index) {
                const event = events.get(index)
                if (event.eventId === pendingCalendarSearchEventId) {
                    pendingCalendarSearchEventId = ""
                    if (window.loadedCalendarPage)
                        Qt.callLater(() => window.loadedCalendarPage.openEventDetail(event.title, event.eventDate, event.eventId))
                    break
                }
            }
        }
    }
    function applyCalendarSearchResults() {
        calendarSearchResults.clear()
        let rows = []
        try { rows = JSON.parse(AppBackend.calendarSearchJson || "[]") } catch (error) {}
        for (const row of rows) {
            const start = new Date(row.accountStartsAt ? row.accountStartsAt + "Z" : row.startsAt)
            const end = new Date(row.accountEndsAt ? row.accountEndsAt + "Z" : row.endsAt)
            if (isNaN(start.getTime()) || isNaN(end.getTime())) continue
            const pad = value => String(value).padStart(2, "0")
            const civilDate = new Date(start.getUTCFullYear(), start.getUTCMonth(), start.getUTCDate(), 12)
            calendarSearchResults.append({ eventId: row.id, title: row.title, startsAt: row.accountStartsAt || row.startsAt, endsAt: row.accountEndsAt || row.endsAt, rawStartsAt: row.startsAt, rawEndsAt: row.endsAt, allDay: row.allDay === true, location: row.location || "", hour: row.allDay ? "Dia todo" : pad(start.getUTCHours()) + ":" + pad(start.getUTCMinutes()), dateLabel: civilDate.toLocaleDateString(window.localeChoiceCode()), people: row.location || "" })
        }
    }
    function navigateToCalendarSearchResult(eventId, startsAt) {
        const target = new Date(String(startsAt).slice(0, 10) + "T12:00:00Z")
        const today = calendarTodayDate()
        const firstDay = calendarFirstDay()
        const targetWeek = new Date(Date.UTC(target.getUTCFullYear(), target.getUTCMonth(), target.getUTCDate() - ((target.getUTCDay() - firstDay + 7) % 7), 12))
        const currentWeek = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth(), today.getUTCDate() - ((today.getUTCDay() - firstDay + 7) % 7), 12))
        calendarOffset = Math.round((targetWeek.getTime() - currentWeek.getTime()) / 604800000)
        calendarDayOffset = (target.getUTCDay() - firstDay + 7) % 7
        if (calendarView === "Mês")
            calendarMonthOffset = (target.getUTCFullYear() - today.getUTCFullYear()) * 12 + target.getUTCMonth() - today.getUTCMonth()
        pendingCalendarSearchEventId = eventId
        page = "Calendário"
        Qt.callLater(() => refreshCalendar(true))
    }
    function refreshCalendar(force) {
        if (page !== "Calendário" || AppBackend.authState !== 2) return
        let first
        let count
        if (calendarView === "Mês") {
            first = calendarMonthGridDate(0)
            count = calendarMonthGridDayCount()
        } else if (calendarView === "Dia") {
            const week = calendarWeekStartDate()
            first = new Date(Date.UTC(week.getUTCFullYear(), week.getUTCMonth(), week.getUTCDate() + calendarOffset * 7 + calendarDayOffset, 12))
            count = 1
        } else {
            const week = calendarWeekStartDate()
            first = new Date(Date.UTC(week.getUTCFullYear(), week.getUTCMonth(), week.getUTCDate() + calendarOffset * 7, 12))
            count = 7
        }
        const start = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth(), first.getUTCDate()))
        const end = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth(), first.getUTCDate() + count))
        AppBackend.load_calendar_range(start.toISOString().slice(0, 10) + "T00:00:00", end.toISOString().slice(0, 10) + "T00:00:00", force === true)
    }
    Timer {
        interval: 300000
        repeat: true
        running: window.page === "Calendário" && AppBackend.authState === 2 && window.visible && window.visibility !== Window.Hidden && window.visibility !== Window.Minimized
        onTriggered: window.refreshCalendar(false)
    }
    function syncVisibleChatNow() {
        if (window.page !== "Chat" || AppBackend.authState !== 2
            || !window.visible || !window.active
            || window.visibility === Window.Hidden || window.visibility === Window.Minimized
            || !window.backendSelectedChatId.length) return
        AppBackend.sync_visible_chat(window.backendSelectedChatId)
    }
    onActiveChanged: if (active) syncVisibleChatNow()
    onVisibleChanged: if (visible) syncVisibleChatNow()
    Timer {
        interval: 10000
        repeat: true
        running: window.page === "Chat" && AppBackend.authState === 2
            && window.visible && window.active
            && window.visibility !== Window.Hidden && window.visibility !== Window.Minimized
            && window.backendSelectedChatId.length > 0
        onTriggered: window.syncVisibleChatNow()
    }
    function applyChatAvatarMembers() {
        let payload = {}
        try { payload = JSON.parse(AppBackend.chatAvatarMembersJson || "{}") } catch (error) { return }
        const profileUpdates = JSON.parse(AppBackend.chatProfilesJson || "{}")
        mergeChatProfileUpdates(profileUpdates)
        const avatarSource = String(payload.customAvatarSource || "")
        if (avatarSource && payload.chatId) {
            const nextCustomAvatars = Object.assign({}, chatCustomAvatars)
            nextCustomAvatars[payload.chatId] = avatarSource
            chatCustomAvatars = nextCustomAvatars
        }
        for (let index = 0; index < conversations.count; index++) {
            if (conversations.get(index).chatId === payload.chatId) {
                conversations.setProperty(index, "membersJson", JSON.stringify(payload.members || []))
                break
            }
        }
    }
    function requestGroupAvatarMembers(chatId) {
        if (!chatId || requestedGroupAvatarChats[chatId]) return
        const next = Object.assign({}, requestedGroupAvatarChats)
        next[chatId] = true
        requestedGroupAvatarChats = next
        AppBackend.load_chat_avatar_members(chatId)
    }
    function applyBackendChatSections() {
        if (AppBackend.authState !== 2) return
        let rows = []
        try { rows = JSON.parse(AppBackend.chatSectionsJson || "[]") } catch (error) { rows = [] }
        const normalizedRows = ChatSectionProjection.withFallbackSections(
            rows,
            window.tr("chat-sections.favorites", "Favoritos"),
            window.tr("chat-sections.conversations", "Conversas")
        )
        chatSections.clear()
        const collapsed = Object.assign({}, chatSectionsCollapsed)
        for (const row of normalizedRows) {
            chatSections.append({ sectionId: row.id, title: row.title, kind: row.kind, expanded: row.expanded, chatIdsJson: JSON.stringify(row.chatIds) })
            collapsed[row.id] = row.expanded === false
        }
        chatSectionsCollapsed = collapsed
        Qt.callLater(() => window.reorderBackendConversations())
    }
    function compareActivityRows(left, right) {
        const leftAt = left.effectiveActivityAt ? Date.parse(left.effectiveActivityAt) : NaN
        const rightAt = right.effectiveActivityAt ? Date.parse(right.effectiveActivityAt) : NaN
        if (Number.isFinite(leftAt) || Number.isFinite(rightAt)) {
            if (!Number.isFinite(leftAt)) return 1
            if (!Number.isFinite(rightAt)) return -1
            if (leftAt !== rightAt) return rightAt - leftAt
        }
        const leftOrder = left.catalogOrder === null || left.catalogOrder === undefined ? Infinity : Number(left.catalogOrder)
        const rightOrder = right.catalogOrder === null || right.catalogOrder === undefined ? Infinity : Number(right.catalogOrder)
        if (leftOrder !== rightOrder) return leftOrder - rightOrder
        const leftId = String(left.chatId), rightId = String(right.chatId)
        return leftId === rightId ? 0 : leftId < rightId ? -1 : 1
    }
    function sectionedChatRows(rows) {
        let profile = {}
        try { profile = JSON.parse(AppBackend.profileJson || "{}") } catch (error) {}
        const selfName = String(profile.displayName || profile.userPrincipalName || profile.mail || "Conta").trim() || "Conta"
        const normalizedRows = rows.map(row => row.chatId === "48:notes"
            ? Object.assign({}, row, { title: selfName })
            : row)
        const sectionRows = []
        for (let sectionIndex = 0; sectionIndex < chatSections.count; sectionIndex++) {
            const section = chatSections.get(sectionIndex)
            let chatIds = []
            try { chatIds = JSON.parse(section.chatIdsJson || "[]") } catch (error) { chatIds = [] }
            sectionRows.push({ id: section.sectionId, kind: section.kind, chatIds: chatIds })
        }
        const rowsWithSelfChat = ChatSectionProjection.includeSelfChatRow(
            normalizedRows, sectionRows, selfName, currentUserId
        )
        const byId = new Map(rowsWithSelfChat.map(row => [row.chatId, row]))
        // The React list treats every explicit folder membership as assigned
        // before it materializes the default Conversations section. Without
        // this reservation, chats from a later custom folder are consumed by
        // Conversations first and never reach their own section.
        const explicitSectionMembership = new Set()
        for (const section of sectionRows) {
            if (section.kind === "conversations") continue
            for (const id of section.chatIds) explicitSectionMembership.add(id)
        }
        const assigned = new Set()
        const output = []
        for (let sectionIndex = 0; sectionIndex < chatSections.count; sectionIndex++) {
            const section = chatSections.get(sectionIndex)
            const ids = sectionRows[sectionIndex].chatIds
            if (section.kind === "conversations") {
                const remaining = rowsWithSelfChat.filter(row => !assigned.has(row.chatId) && !explicitSectionMembership.has(row.chatId) && !ids.includes(row.chatId) && (!row.meeting || row.activeMeeting))
                remaining.sort(window.compareActivityRows)
                for (const row of remaining) { assigned.add(row.chatId); output.push(Object.assign({}, row, { section: section.sectionId })) }
                continue
            }
            for (const id of ids) {
                const row = byId.get(id)
                if (!row || assigned.has(id) || (row.meeting && !row.activeMeeting)) continue
                assigned.add(id)
                output.push(Object.assign({}, row, { section: section.sectionId }))
            }
        }
        // If the account has not returned a folder snapshot yet, keep the
        // authenticated catalog visible under its canonical Conversations section.
        if (!chatSections.count) {
            const fallback = rowsWithSelfChat.filter(row => !row.meeting || row.activeMeeting).slice().sort(window.compareActivityRows)
            for (const row of fallback) output.push(Object.assign({}, row, { section: "conversations" }))
        }
        return output
    }
    function reorderBackendConversations() {
        const current = []
        for (let index = 0; index < conversations.count; index++) current.push(conversations.get(index))
        const desired = window.sectionedChatRows(current)
        for (let target = 0; target < desired.length; target++) {
            const id = desired[target].chatId
            let source = target
            while (source < conversations.count && conversations.get(source).chatId !== id) source++
            if (source >= conversations.count) {
                conversations.append(desired[target])
                source = conversations.count - 1
            }
            if (source !== target) conversations.move(source, target, 1)
            const currentRow = conversations.get(target)
            if (currentRow.section !== desired[target].section) conversations.setProperty(target, "section", desired[target].section)
        }
    }
    function applyBackendConversations() {
        if (AppBackend.authState !== 2) return
        let rows = []
        try { rows = JSON.parse(AppBackend.conversationsJson || "[]") } catch (error) { rows = [] }
        rows = window.sectionedChatRows(rows)
        conversations.clear()
        for (const row of rows) conversations.append(row)
        if (rows.length) {
            const preferred = rows.find((row) => row.chatId === AppBackend.selectedChatId)
            const selectedRow = preferred || rows.find((row) => row.title === selectedChat) || rows[0]
            const selected = selectedRow.title
            const item = rows.find((row) => row.chatId === selectedRow.chatId)
            if (item && backendSelectedChatId !== item.chatId) {
                messageListOlderPageArmed = false
                backendSelectedChatId = item.chatId
                AppBackend.select_chat(item.chatId)
            }
            if (selectedChat !== selected) selectedChat = selected
            refreshChatMembers(selected, item.chatId)
        } else {
            selectedChat = ""
            backendSelectedChatId = ""
            positionedMessageChatId = ""
            messageListOlderPageArmed = false
            messages.clear()
        }
    }
    function refreshUnreadChatStates() {
        if (AppBackend.authState !== 2) return
        const ids = []
        for (let index = 0; index < conversations.count && ids.length < 200; ++index) {
            const row = conversations.get(index)
            if (row.unreadKnown !== true && row.chatId) ids.push(row.chatId)
        }
        if (ids.length) AppBackend.load_chat_unread_states(JSON.stringify(ids))
    }
    function applyBackendUnreadStates() {
        let states = []
        try { states = JSON.parse(AppBackend.chatUnreadStatesJson || "[]") } catch (error) { states = [] }
        for (const state of states) {
            for (let index = 0; index < conversations.count; ++index) {
                if (conversations.get(index).chatId !== state.chatId) continue
                conversations.setProperty(index, "unreadKnown", true)
                conversations.setProperty(index, "unread", state.isUnread === true ? "1" : "")
                break
            }
        }
    }
    function applyBackendChatSyncUpdates() {
        if (AppBackend.authState !== 2) return
        let rows = []
        try { rows = JSON.parse(AppBackend.chatSyncUpdatesJson || "[]") } catch (error) { rows = [] }
        for (const row of rows) {
            let index = -1
            for (let itemIndex = 0; itemIndex < conversations.count; itemIndex++) {
                if (conversations.get(itemIndex).chatId === row.chatId) {
                    index = itemIndex
                    break
                }
            }
            if (index < 0) {
                conversations.append(row)
                continue
            }
            for (const role of Object.keys(row)) {
                if (role !== "section") conversations.setProperty(index, role, row[role])
            }
        }
        window.reorderBackendConversations()
    }
    function appendBackendConversations() {
        if (AppBackend.authState !== 2) return
        let rows = []
        try { rows = JSON.parse(AppBackend.nextConversationsJson || "[]") } catch (error) { rows = [] }
        const existing = new Set()
        for (let index = 0; index < conversations.count; index++)
            existing.add(conversations.get(index).chatId)
        for (const row of rows)
            if (!existing.has(row.chatId)) conversations.append(row)
        existing.clear()
        window.reorderBackendConversations()
    }
    function trimBackendMessageWindowFromStart() {
        let removed = 0
        while (messages.count > maxMaterializedChatMessages) {
            let removeIndex = -1
            for (let index = 0; index < messages.count; ++index) {
                let pinned = false
                for (let pin = 0; pin < pinnedMessages.count; ++pin) {
                    if (pinnedMessages.get(pin).messageIndex === index) { pinned = true; break }
                }
                if (!pinned) { removeIndex = index; break }
            }
            if (removeIndex < 0) break
            messages.remove(removeIndex)
            ++removed
            for (let pin = 0; pin < pinnedMessages.count; ++pin) {
                const oldIndex = pinnedMessages.get(pin).messageIndex
                if (oldIndex > removeIndex) pinnedMessages.setProperty(pin, "messageIndex", oldIndex - 1)
            }
            if (messageActionIndex > removeIndex) messageActionIndex--
            if (forwardMessageIndex > removeIndex) forwardMessageIndex--
            if (editMessageIndex > removeIndex) editMessageIndex--
            if (deleteMessageIndex > removeIndex) deleteMessageIndex--
        }
        if (removed) {
            messageWindowHasOlder = true
            syncPinnedPrimary()
        }
        return removed
    }
    function applyBackendMessages() {
        if (AppBackend.authState !== 2) return
        const selectedChatId = backendSelectedChatId
        const isNewSelection = selectedChatId.length > 0 && positionedMessageChatId !== selectedChatId
        const wasFollowingLatest = !isNewSelection && messageList.atYEnd
        const optimisticRows = []
        for (let index = 0; index < messages.count; index++) {
            const row = messages.get(index)
            const context = window.pendingSendContexts[row.messageId]
            if (row.deliveryState === "pending" && context && context.chatId === selectedChatId)
                optimisticRows.push(row)
        }
        let rows = []
        try { rows = JSON.parse(AppBackend.messagesJson || "[]") } catch (error) { rows = [] }
        if (isNewSelection) {
            messageWindowHasNewer = false
            messageWindowHasOlder = AppBackend.hasMoreOlderMessages
            messages.clear()
            for (const row of rows) messages.append(row)
            for (const optimistic of optimisticRows) {
                let alreadyPresent = false
                for (let index = 0; index < messages.count; index++) {
                    if (messages.get(index).messageId === optimistic.messageId) {
                        alreadyPresent = true
                        break
                    }
                }
                if (!alreadyPresent) messages.append(optimistic)
            }
        } else {
            for (const row of rows) {
                let existingIndex = -1
                for (let index = 0; index < messages.count; index++) {
                    if (row.messageId && messages.get(index).messageId === row.messageId) {
                        existingIndex = index
                        break
                    }
                }
                if (existingIndex >= 0) {
                    const current = messages.get(existingIndex)
                    for (const role of Object.keys(row)) {
                        if (current[role] !== row[role])
                            messages.setProperty(existingIndex, role, row[role])
                    }
                    continue
                }
                if (!row.messageId || !row.createdAt) {
                    messages.append(row)
                    continue
                }
                let insertAt = messages.count
                for (let index = 0; index < messages.count; index++) {
                    const current = messages.get(index)
                    if (!current.createdAt
                        || row.createdAt < current.createdAt
                        || (row.createdAt === current.createdAt && row.messageId < current.messageId)) {
                        insertAt = index
                        break
                    }
                }
                if (!wasFollowingLatest && messages.count >= maxMaterializedChatMessages) {
                    // Do not evict the range the user is reading just because
                    // a realtime/latest-page refresh arrived. The persisted
                    // local timeline is fetched in small pages on scroll down.
                    messageWindowHasNewer = true
                    continue
                }
                messages.insert(insertAt, row)
            }
            if (wasFollowingLatest) trimBackendMessageWindowFromStart()
        }
        if (isNewSelection) {
            window.pendingInitialMessageScrollChatId = selectedChatId
            initialMessageScrollTimer.restart()
        } else if (wasFollowingLatest) {
            Qt.callLater(function() {
                if (window.backendSelectedChatId === selectedChatId)
                    messageList.contentY = Math.max(0, messageList.contentHeight - messageList.height)
            })
        }
        const latestPending = optimisticRows.length ? optimisticRows[optimisticRows.length - 1] : null
        if (latestPending) {
            for (let index = 0; index < conversations.count; index++) {
                if (conversations.get(index).chatId !== selectedChatId) continue
                conversations.setProperty(index, "preview", window.tr("chat-preview.you", "Você") + ": " + latestPending.body)
                conversations.setProperty(index, "time", "agora")
                break
            }
        } else if (rows.length && rows[rows.length - 1].mine && backendSelectedChatId.length) {
            for (let index = 0; index < conversations.count; index++) {
                if (conversations.get(index).chatId === backendSelectedChatId) {
                    conversations.setProperty(index, "preview", window.tr("chat-preview.you", "Você") + ": " + rows[rows.length - 1].body)
                    conversations.setProperty(index, "time", rows[rows.length - 1].time || "agora")
                    break
                }
            }
        }
        pinnedMessages.clear()
        syncPinnedPrimary()
    }
    function optimisticTextBlocks(body, mentions) {
        const text = String(body || "")
        const ranges = (Array.isArray(mentions) ? mentions : []).slice().sort(function(a, b) { return Number(a.start) - Number(b.start) })
        const blocks = []
        let cursor = 0
        for (const mention of ranges) {
            const start = Math.max(cursor, Number(mention.start) || 0)
            const end = Math.min(text.length, start + Math.max(0, Number(mention.length) || 0))
            if (start > cursor) blocks.push({ kind: "text", text: text.slice(cursor, start) })
            if (end > start) blocks.push({ kind: "mention", text: text.slice(start, end), userId: String(mention.userId || "") })
            cursor = Math.max(cursor, end)
        }
        if (cursor < text.length) blocks.push({ kind: "text", text: text.slice(cursor) })
        return blocks.length ? blocks : [{ kind: "text", text: text }]
    }
    function optimisticContentJson(body, mentions, attachmentName, attachmentPath, attachmentKind) {
        const blocks = String(body || "").length ? optimisticTextBlocks(body, mentions) : []
        const attachments = []
        if (attachmentName && attachmentKind === "image") {
            blocks.push({ kind: "image", source: { kind: "local", url: attachmentPath }, url: attachmentPath, alt: attachmentName, width: 0, height: 0 })
        } else if (attachmentName) {
            attachments.push({ name: attachmentName, contentType: "application/octet-stream", path: attachmentPath })
        }
        return JSON.stringify({ blocks: blocks, attachments: attachments, mentions: [] })
    }
    function appendOptimisticMessage(clientMessageId, chatId, title, body, mentions, important, attachmentName, attachmentPath, attachmentKind) {
        const now = new Date()
        const createdAt = now.toISOString()
        const displayBody = String(body || (attachmentName ? "📎 " + attachmentName : ""))
        const currentProfile = window.currentUserChatProfile || ({})
        const message = {
            messageId: clientMessageId,
            createdAt: createdAt,
            senderId: window.currentUserId,
            author: String(currentProfile.displayName || window.tr("chat-preview.you", "Você")),
            initials: String(currentProfile.initials || window.currentUserInitials || "?"),
            tint: "#7772b4",
            time: Qt.formatTime(now, "hh:mm"),
            date: Qt.formatDate(now, "yyyy-MM-dd"),
            deliveryState: "pending",
            body: displayBody,
            contentJson: optimisticContentJson(body, mentions, attachmentName, attachmentPath, attachmentKind),
            mine: true,
            reaction: "",
            hasAttachment: attachmentName.length > 0,
            important: important
        }
        messages.append(message)
        clearedChatHistory[title] = false
        messageHistory[title] = snapshotCurrentMessages()
        const preview = window.tr("chat-preview.you", "Você") + ": " + displayBody
        for (let index = 0; index < conversations.count; index++) {
            if (conversations.get(index).chatId !== chatId) continue
            conversations.setProperty(index, "preview", preview)
            conversations.setProperty(index, "time", "agora")
            break
        }
        window.pendingSendContexts = Object.assign({}, window.pendingSendContexts, {
            [clientMessageId]: { chatId: chatId, title: title }
        })
        scrollMessageListToLatest()
        return message
    }
    function reconcileOptimisticMessage(resultJson) {
        let result = null
        try { result = JSON.parse(resultJson || "") } catch (error) { return }
        if (!result || !result.clientMessageId) return
        const context = window.pendingSendContexts[result.clientMessageId]
        if (!context) return
        const pending = Object.assign({}, window.pendingSendContexts)
        delete pending[result.clientMessageId]
        window.pendingSendContexts = pending

        if (context.chatId === backendSelectedChatId) {
            for (let index = 0; index < messages.count; index++) {
                if (messages.get(index).messageId !== result.clientMessageId) continue
                if (result.message) messages.set(index, result.message)
                else messages.setProperty(index, "deliveryState", "failed")
                messageHistory[context.title] = snapshotCurrentMessages()
                break
            }
        } else {
            const history = messageHistory[context.title] ? messageHistory[context.title].slice() : []
            for (let index = 0; index < history.length; index++) {
                if (history[index].messageId !== result.clientMessageId) continue
                history[index] = result.message || Object.assign({}, history[index], { deliveryState: "failed" })
                messageHistory[context.title] = history
                break
            }
        }
        if (result.message) {
            const row = result.message
            const preview = window.tr("chat-preview.you", "Você") + ": " + row.body
            for (let index = 0; index < conversations.count; index++) {
                if (conversations.get(index).chatId !== context.chatId) continue
                conversations.setProperty(index, "preview", preview)
                conversations.setProperty(index, "time", row.time || "agora")
                break
            }
        }
    }
    function scrollMessageListToLatest() {
        Qt.callLater(function() {
            messageList.contentY = Math.max(0, messageList.contentHeight - messageList.height)
        })
    }
    function navigateToQuotedMessage(messageId) {
        const targetId = String(messageId || "").trim()
        if (!targetId) return
        selectedTab = "chat"
        page = "Chat"
        for (let index = 0; index < messages.count; index++) {
            if (String(messages.get(index).messageId || "") !== targetId) continue
            Qt.callLater(function() { messageList.positionViewAtIndex(index, ListView.Center) })
            pendingQuotedMessageId = ""
            pendingQuotedMessageChatId = ""
            pendingQuotedMessageCursorId = ""
            return
        }
        if (AppBackend.authState !== 2 || !backendSelectedChatId.length) {
            serviceNotice = "A mensagem citada não está disponível nesta conversa."
            return
        }
        pendingQuotedMessageId = targetId
        pendingQuotedMessageChatId = backendSelectedChatId
        pendingQuotedMessageCursorId = ""
        continueQuotedMessageNavigation()
    }
    function continueQuotedMessageNavigation() {
        if (!pendingQuotedMessageId.length) return
        if (pendingQuotedMessageChatId !== backendSelectedChatId) {
            pendingQuotedMessageId = ""
            pendingQuotedMessageChatId = ""
            pendingQuotedMessageCursorId = ""
            return
        }
        for (let index = 0; index < messages.count; index++) {
            if (String(messages.get(index).messageId || "") !== pendingQuotedMessageId) continue
            const targetIndex = index
            pendingQuotedMessageId = ""
            pendingQuotedMessageChatId = ""
            pendingQuotedMessageCursorId = ""
            Qt.callLater(function() { messageList.positionViewAtIndex(targetIndex, ListView.Center) })
            return
        }
        if (AppBackend.loadingOlderMessages) return
        if (AppBackend.authState !== 2 || !AppBackend.hasMoreOlderMessages || messages.count === 0) {
            pendingQuotedMessageId = ""
            pendingQuotedMessageChatId = ""
            pendingQuotedMessageCursorId = ""
            serviceNotice = "A mensagem citada não está disponível no histórico carregado."
            return
        }
        const oldest = messages.get(0)
        if (!oldest.createdAt || !oldest.messageId || pendingQuotedMessageCursorId === oldest.messageId) {
            pendingQuotedMessageId = ""
            pendingQuotedMessageChatId = ""
            pendingQuotedMessageCursorId = ""
            serviceNotice = "Não foi possível localizar a mensagem citada no histórico."
            return
        }
        pendingQuotedMessageCursorId = oldest.messageId
        AppBackend.load_older_messages(backendSelectedChatId, oldest.createdAt, oldest.messageId)
    }
    function applyOlderBackendMessages() {
        if (AppBackend.authState !== 2
            || !backendSelectedChatId.length
            || positionedMessageChatId !== backendSelectedChatId) return
        let rows = []
        try { rows = JSON.parse(AppBackend.olderMessagesJson || "[]") } catch (error) { rows = [] }
        if (!rows.length) {
            messageWindowHasOlder = AppBackend.hasMoreOlderMessages
            return
        }

        const anchorIndex = messageList.indexAt(16, 8)
        const anchorId = anchorIndex >= 0 && anchorIndex < messages.count ? messages.get(anchorIndex).messageId : ""
        const anchorItem = anchorIndex >= 0 ? messageList.itemAtIndex(anchorIndex) : null
        const anchorOffset = anchorItem ? messageList.contentY - anchorItem.y : 0
        const existingIds = new Set()
        for (let index = 0; index < messages.count; index++) {
            const row = messages.get(index)
            if (row.messageId) existingIds.add(row.messageId)
        }
        let inserted = 0
        for (const row of rows) {
            if (!row.messageId || existingIds.has(row.messageId)) continue
            messages.insert(inserted++, row)
            existingIds.add(row.messageId)
        }
        if (!inserted) return

        // Trim rows from the far end, which is outside the user's current view
        // at the oldest edge. Keep pinned rows when possible; the retained
        // window may exceed its target only when every retained row is pinned.
        while (messages.count > maxMaterializedChatMessages) {
            let removeIndex = -1
            for (let index = messages.count - 1; index >= 0; --index) {
                let pinned = false
                for (let pin = 0; pin < pinnedMessages.count; ++pin) {
                    if (pinnedMessages.get(pin).messageIndex === index) { pinned = true; break }
                }
                if (!pinned) { removeIndex = index; break }
            }
            if (removeIndex < 0) break
            messages.remove(removeIndex)
            for (let pin = 0; pin < pinnedMessages.count; ++pin) {
                const oldIndex = pinnedMessages.get(pin).messageIndex
                if (oldIndex > removeIndex) pinnedMessages.setProperty(pin, "messageIndex", oldIndex - 1)
            }
            if (messageActionIndex > removeIndex) messageActionIndex--
            if (forwardMessageIndex > removeIndex) forwardMessageIndex--
            if (editMessageIndex > removeIndex) editMessageIndex--
            if (deleteMessageIndex > removeIndex) deleteMessageIndex--
            messageWindowHasNewer = true
        }
        messageWindowHasOlder = AppBackend.hasMoreOlderMessages

        // Keep the same visible conversation rows in place while older rows are
        // inserted above them in chronological order.
        Qt.callLater(function() {
            if (window.backendSelectedChatId !== AppBackend.selectedChatId) return
            if (anchorId.length) {
                for (let index = 0; index < messages.count; ++index) {
                    if (messages.get(index).messageId !== anchorId) continue
                    const item = messageList.itemAtIndex(index)
                    if (item) messageList.contentY = Math.max(0, item.y + anchorOffset)
                    break
                }
            }
        })
    }
    function applyNewerBackendMessages() {
        if (AppBackend.authState !== 2
            || !backendSelectedChatId.length
            || positionedMessageChatId !== backendSelectedChatId) return
        let rows = []
        try { rows = JSON.parse(AppBackend.newerMessagesJson || "[]") } catch (error) { rows = [] }
        const wasFollowingLatest = messageList.contentY + messageList.height >= messageList.contentHeight - 72
        const existingIds = new Set()
        for (let index = 0; index < messages.count; ++index) {
            const id = messages.get(index).messageId
            if (id) existingIds.add(id)
        }
        for (const row of rows) {
            if (row.messageId && existingIds.has(row.messageId)) continue
            messages.append(row)
            if (row.messageId) existingIds.add(row.messageId)
        }
        trimBackendMessageWindowFromStart()
        messageWindowHasNewer = AppBackend.hasMoreNewerMessages
        if (wasFollowingLatest) Qt.callLater(() => messageList.contentY = Math.max(0, messageList.contentHeight - messageList.height))
    }
    function requestNewerMessagesIfNeeded() {
        if (page !== "Chat"
            || selectedTab !== "chat"
            || AppBackend.authState !== 2
            || positionedMessageChatId !== backendSelectedChatId
            || !backendSelectedChatId.length
            || !messageListNewerPageArmed
            || (!messageWindowHasNewer && !AppBackend.hasMoreNewerMessages)
            || AppBackend.loadingNewerMessages
            || messageList.contentY + messageList.height < messageList.contentHeight - 72
            || messages.count === 0) return
        const newest = messages.get(messages.count - 1)
        if (!newest.createdAt || !newest.messageId) return
        messageListNewerPageArmed = false
        AppBackend.load_newer_messages(backendSelectedChatId, newest.createdAt, newest.messageId)
    }
    function requestOlderMessagesIfNeeded() {
        if (page !== "Chat"
            || selectedTab !== "chat"
            || AppBackend.authState !== 2
            || !messageListOlderPageArmed
            || positionedMessageChatId !== backendSelectedChatId
            || !backendSelectedChatId.length
            || (!messageWindowHasOlder && !AppBackend.hasMoreOlderMessages)
            || AppBackend.loadingOlderMessages
            || messageList.contentY > 72
            || messages.count === 0) return
        const oldest = messages.get(0)
        if (!oldest.createdAt || !oldest.messageId) return
        // Programmatic contentY changes during startup and after prepending a
        // page must never recursively drain the conversation history. One
        // deliberate user scroll near the top authorizes exactly one page.
        messageListOlderPageArmed = false
        messageListNewerPageArmed = false
        AppBackend.load_older_messages(backendSelectedChatId, oldest.createdAt, oldest.messageId)
    }
    function applyBackendChatMembers() {
        if (AppBackend.authState !== 2) return
        let rows = []
        try { rows = JSON.parse(AppBackend.chatMembersJson || "[]") } catch (error) { rows = [] }
        chatMembers.clear()
        for (const row of rows) chatMembers.append(row)
    }
    function saveWindowState() {
        if (!windowStatePersistenceReady) return
        uiSettings.windowGeometrySaved = true
        uiSettings.windowMaximized = window.visibility === Window.Maximized
        uiSettings.windowScreen = Screen.name
        if (window.visibility === Window.Windowed) {
            uiSettings.windowX = Math.round(window.x)
            uiSettings.windowY = Math.round(window.y)
            uiSettings.windowWidth = Math.round(window.width)
            uiSettings.windowHeight = Math.round(window.height)
        }
    }
    onXChanged: if (window.visibility === Window.Windowed) saveWindowState()
    onYChanged: if (window.visibility === Window.Windowed) saveWindowState()
    onWidthChanged: if (window.visibility === Window.Windowed) saveWindowState()
    onHeightChanged: if (window.visibility === Window.Windowed) saveWindowState()
    onVisibilityChanged: function(visibility) {
        saveWindowState()
        if (visibility !== Window.Hidden && visibility !== Window.Minimized && page === "Calendário")
            Qt.callLater(() => refreshCalendar(false))
    }
    onChatListWidthChanged: uiSettings.chatListWidth = chatListWidth
    onPageChanged: { pageIntro.restart(); if (page === "Buscar") refreshSearchIndex(); if (page === "Calendário") { AppBackend.load_calendar_categories(); Qt.callLater(() => refreshCalendar(false)) } }
    onSelectedTeamNameChanged: teamChannelView = "messages"
    onSelectedTeamChannelChanged: teamChannelView = "messages"
    onSearchTextChanged: if (page === "Buscar") refreshSearchIndex()
    Behavior on canvas { ColorAnimation { duration: 170 } }
    Behavior on panel { ColorAnimation { duration: 170 } }
    Behavior on raised { ColorAnimation { duration: 170 } }
    Behavior on ink { ColorAnimation { duration: 170 } }
    Behavior on secondary { ColorAnimation { duration: 170 } }
    Behavior on outgoing { ColorAnimation { duration: 170 } }

    NumberAnimation { id: pageIntro; target: mainPages; property: "opacity"; from: 0.72; to: 1; duration: 180; easing.type: Easing.OutCubic }

    function beginMeeting(title) {
        const resolvedTitle = (title || "Reunião instantânea").trim()
        const requestId = String(Date.now()) + "-" + Math.random().toString(36).slice(2, 10)
        activeMeetingRequestKind = "join"
        activeMeetingRequestId = requestId
        const joinWindow = ensureMeetingPrejoin()
        joinWindow.meetingTitle = resolvedTitle
        joinWindow.joinUrl = ""
        joinWindow.meetingData = ({})
        joinWindow.joinIssue = ""
        joinWindow.preparingMeeting = true
        joinWindow.visible = true
        joinWindow.raise()
        joinWindow.requestActivate()
        AppBackend.create_instant_meeting(resolvedTitle, requestId)
    }
    function ensureMeetingPrejoin() {
        if (!prejoinWindow)
            prejoinWindow = meetingPrejoinComponent.createObject(window)
        return prejoinWindow
    }
    function ensureLiveMeeting() {
        if (!liveMeeting)
            liveMeeting = liveMeetingComponent.createObject(window)
        return liveMeeting
    }
    function releaseMeetingPrejoin() {
        if (!prejoinWindow || prejoinWindow.visible) return
        const closedWindow = prejoinWindow
        prejoinWindow = null
        closedWindow.destroy()
    }
    function createQuickMeetingLink(title) {
        const resolvedTitle = (title || "Reunião instantânea").trim()
        const requestId = String(Date.now()) + "-" + Math.random().toString(36).slice(2, 10)
        activeMeetingRequestKind = "link"
        activeMeetingRequestId = requestId
        quickMeetingLink = ""
        quickMeetingIssue = ""
        if (loadedCalendarPage) loadedCalendarPage.setQuickMeetingLink(quickMeetingLink, quickMeetingIssue)
        AppBackend.create_instant_meeting(resolvedTitle, requestId)
    }
    function applyMeetingCreationResult() {
        if (!activeMeetingRequestId || AppBackend.meetingRequestId !== activeMeetingRequestId || AppBackend.meetingBusy) return
        if (AppBackend.meetingIssue) {
            const message = window.localizeBackendIssue(AppBackend.meetingIssue)
            if (activeMeetingRequestKind === "link") {
                quickMeetingLink = ""
                quickMeetingIssue = message
                if (loadedCalendarPage) loadedCalendarPage.setQuickMeetingLink(quickMeetingLink, quickMeetingIssue)
            }
            else {
                prejoinWindow.preparingMeeting = false
                prejoinWindow.joinIssue = message
            }
            return
        }
        if (!AppBackend.meetingResultJson) return
        let meeting = null
        try { meeting = JSON.parse(AppBackend.meetingResultJson) } catch (error) { meeting = null }
        if (!meeting || !meeting.joinUrl) return
        if (activeMeetingRequestKind === "link") {
            quickMeetingLink = meeting.joinUrl
            quickMeetingIssue = ""
            if (loadedCalendarPage) loadedCalendarPage.setQuickMeetingLink(quickMeetingLink, quickMeetingIssue)
        } else {
            prejoinWindow.meetingTitle = meeting.title || prejoinWindow.meetingTitle
            prejoinWindow.joinUrl = meeting.joinUrl
            prejoinWindow.meetingData = meeting.meetingData || ({})
            prejoinWindow.preparingMeeting = false
        }
    }
    function openGlobalSearchMessage(chatTitle, messageIndex) {
        changeConversation(chatTitle)
        page = "Chat"
        Qt.callLater(function() { messageList.positionViewAtIndex(messageIndex, ListView.Center) })
    }
    function currentLocale() {
        const preference = localeChoiceCode()
        if (["pt-BR", "es", "en-US", "fr"].includes(preference)) return preference
        const system = Qt.locale().name.replace("_", "-").toLowerCase()
        if (system.startsWith("es")) return "es"
        if (system.startsWith("fr")) return "fr"
        if (system.startsWith("en")) return "en-US"
        return "pt-BR"
    }
    function localeChoiceCode() {
        return ({ "Português (Brasil)": "pt-BR", "Español": "es", "English (United States)": "en-US", "Français": "fr", "system": "Sistema" })[localeChoice] || localeChoice
    }
    function tr(key, fallback, values) {
        const localeCatalog = messageCatalog.catalogs[currentLocale()]
        let result = localeCatalog && localeCatalog[key] ? localeCatalog[key] : fallback
        if (values) for (const name in values) result = result.split("{" + name + "}").join(String(values[name]))
        return result
    }
    function localizeBackendIssue(raw) {
        return BackendIssue.format(raw, messageCatalog.catalogs[currentLocale()])
    }
    function localizeBackendText(raw) {
        const catalog = messageCatalog.catalogs[currentLocale()]
        return String(raw || "").replace(/⟪i18n:([^⟫]+)⟫/g, function(token, descriptor) {
            const parts = descriptor.split("|")
            let text = String(catalog[parts[0]] || token)
            if (parts.length > 1 && parts[1].startsWith("count=")) {
                const count = Number(parts[1].slice(6))
                const plural = text.match(/\{count, plural, one \{([^}]*)\} other \{([^}]*)\}\}/)
                if (plural) text = (count === 1 ? plural[1] : plural[2]).replace(/#/g, String(count))
            }
            return text
        })
    }
    function mockProfileForUser(userId, displayName) {
        return ChatListMockData.profileFor(userId, displayName)
    }
    function applyChatUserProfile() {
        if (AppBackend.authState !== 2 || !activeUserProfile) return
        let profile = {}
        try { profile = JSON.parse(AppBackend.chatUserProfileJson || "{}") } catch (error) { return }
        if (!profile.id || String(profile.id).replace(/^8:orgid:/i, "").toLowerCase()
            !== String(activeUserProfile.id || "").replace(/^8:orgid:/i, "").toLowerCase()) return
        activeUserProfile = Object.assign({}, activeUserProfile, profile, {
            email: profile.mail || profile.email || ""
        })
        activeUserProfileLoading = false
        activeUserProfileIssue = ""
    }
    function openUserProfile(profile, view) {
        activeUserProfile = profile
        activeUserProfileView = view || "overview"
        activeUserProfileIssue = ""
        const userId = String(profile && profile.id || "").trim()
        activeUserProfileLoading = AppBackend.authState === 2 && userId.length > 0
        if (AppBackend.authState === 2 && !userId.length)
            activeUserProfileIssue = window.localizeBackendIssue(JSON.stringify({ key: "errors.generic" }))
        userProfileDialog.open()
        if (activeUserProfileLoading) AppBackend.load_chat_user_profile(userId)
    }
    function openMentionProfile(userId, displayName) {
        if (AppBackend.authState !== 2) {
            openUserProfile(mockProfileForUser(userId, displayName), "overview")
            return
        }
        const cached = chatProfileForUser(userId) || ({})
        const name = String(cached.displayName || displayName || "Pessoa desconhecida").trim()
        const words = name.split(/\s+/).filter(Boolean)
        const initials = words.length > 1
            ? (words[0][0] + words[words.length - 1][0]).toUpperCase()
            : (words[0] || "?").slice(0, 2).toUpperCase()
        openUserProfile({
            id: String(cached.id || userId).replace(/^8:orgid:/i, ""),
            chatTitle: cached.chatTitle || name,
            displayName: name,
            initials: cached.initials || initials,
            tint: cached.tint || window.brandBright,
            photo: cached.photo || "",
            presence: String(cached.presence || "unknown")
        }, "overview")
    }
    function openMentionConversation(chatTitle) {
        if (AppBackend.authState !== 2) {
            mentionsDialog.close()
            page = "Chat"
            changeConversation(chatTitle)
            return
        }
        pendingMentionChatTitle = String(chatTitle || "").trim()
        resolveMentionConversation()
    }
    function resolveMentionConversation() {
        if (!pendingMentionChatTitle.length) return
        for (let index = 0; index < conversations.count; index++) {
            const row = conversations.get(index)
            if (row.title !== pendingMentionChatTitle) continue
            pendingMentionChatTitle = ""
            mentionsDialog.close()
            page = "Chat"
            changeConversation(row.title, row.chatId)
            return
        }
        if (AppBackend.loadingMoreChats) return
        if (!AppBackend.hasMoreChats) {
            pendingMentionChatTitle = ""
            serviceNotice = window.localizeBackendText("⟪i18n:chat-screen-labels.mentionChatMissing⟫")
            serviceInfo.open()
            return
        }
        AppBackend.load_more_chats()
    }
    function railLabel(name) {
        const keys = { "Atividade": ["app-rail.activity", "Atividade"], "Equipes": ["app-rail.teams", "Equipes"], "Calendário": ["app-rail.calendar", "Calendário"], "Chat": ["app-rail.chat", "Chat"], "Chamadas": ["app-rail.calls", "Chamadas"], "Aplicativos": ["app-rail.apps", "Aplicativos"], "Configurações": ["app-rail.settings", "Configurações"] }
        const entry = keys[name]
        return entry ? tr(entry[0], entry[1]) : name
    }
    function isGroupConversation() {
        for (let i = 0; i < conversations.count; ++i) if (conversations.get(i).title === selectedChat) return conversations.get(i).group
        return false
    }
    function messageMeetingEvent(index) {
        if (index < 0 || index >= messages.count) return null
        try {
            const content = JSON.parse(messages.get(index).contentJson || "{}")
            return content.meetingEvent || null
        } catch (error) {
            return null
        }
    }
    function messageEventIcon(index) {
        const event = messageMeetingEvent(index)
        const message = index >= 0 && index < messages.count ? messages.get(index) : null
        const detail = event && event.detail && typeof event.detail === "object" ? event.detail : {}
        if (event && event.kind === "call" && detail.callEventType === "meeting") return "VideoRegular"
        const body = message ? message.body.toLowerCase() : ""
        if (body.includes(" adicionou ")) return "PersonAddRegular"
        if (body.includes(" removeu ") || body.includes(" saiu ")) return "PersonSubtractRegular"
        if (event && event.kind === "call") return "CallRegular"
        return "PeopleRegular"
    }
    function selectedChatTint() {
        for (let i = 0; i < conversations.count; ++i) if (conversations.get(i).title === selectedChat) return conversations.get(i).tint
        return "#7772b4"
    }
    function messageContinuesPrevious(index) {
        if (index <= 0 || index >= messages.count) return false
        const previous = messages.get(index - 1)
        const current = messages.get(index)
        const previousSystem = previous.deliveryState === "system" || window.messageMeetingEvent(index - 1) !== null
        const currentSystem = current.deliveryState === "system" || window.messageMeetingEvent(index) !== null
        if (previousSystem || currentSystem || previous.deliveryState === "deleted" || current.deliveryState === "deleted") return false
        if (previous.mine !== current.mine) return false
        const previousTime = Date.parse(previous.createdAt || "")
        const currentTime = Date.parse(current.createdAt || "")
        if (!Number.isFinite(previousTime) || !Number.isFinite(currentTime)) {
            if (!previous.date || previous.date !== current.date) return false
            const previousParts = previous.time.split(":").map(Number)
            const currentParts = current.time.split(":").map(Number)
            if (previousParts.length < 2 || currentParts.length < 2) return false
            const elapsedMinutes = currentParts[0] * 60 + currentParts[1] - previousParts[0] * 60 - previousParts[1]
            if (elapsedMinutes < 0 || elapsedMinutes > 5) return false
        } else {
            const previousDate = new Date(previousTime)
            const currentDate = new Date(currentTime)
            if (currentTime < previousTime || currentTime - previousTime > 5 * 60 * 1000) return false
            if (previousDate.getFullYear() !== currentDate.getFullYear()
                    || previousDate.getMonth() !== currentDate.getMonth()
                    || previousDate.getDate() !== currentDate.getDate()) return false
        }
        if (current.mine) return true
        const previousSender = String(previous.senderId || "").replace(/^8:orgid:/i, "").trim().toLowerCase()
        const currentSender = String(current.senderId || "").replace(/^8:orgid:/i, "").trim().toLowerCase()
        if (previousSender.length && currentSender.length) return previousSender === currentSender
        const previousAuthor = String(previous.author || "").trim().toLowerCase()
        return previousAuthor.length > 0 && previousAuthor === String(current.author || "").trim().toLowerCase()
    }
    function messageRowGap(index) {
        if (index < 0 || index >= messages.count - 1) return 0
        const currentIsSystem = messages.get(index).deliveryState === "system" || window.messageMeetingEvent(index) !== null
        const nextIsSystem = messages.get(index + 1).deliveryState === "system" || window.messageMeetingEvent(index + 1) !== null
        if (currentIsSystem && nextIsSystem) return 8
        if (currentIsSystem || nextIsSystem) return 12
        return window.messageContinuesPrevious(index + 1) ? 2 : 12
    }
    function messageContinuesNext(index) {
        return index >= 0 && index < messages.count - 1 && messageContinuesPrevious(index + 1)
    }
    function showOutgoingMessageTime(index) {
        if (index < 0 || index >= messages.count) return false
        const current = messages.get(index)
        if (!current.mine) return false
        if (index === 0) return true
        const previous = messages.get(index - 1)
        return !previous.mine || previous.date !== current.date || previous.time !== current.time
    }
    function toggleMessageReaction(index, emoji) {
        if (index < 0 || index >= messages.count) return
        const current = messages.get(index).reaction.trim()
        const currentEmoji = current.split(/\s+/)[0]
        messages.setProperty(index, "reaction", currentEmoji === emoji ? "" : emoji + " 1")
    }
    function refreshChatMembers(title, requestedChatId) {
        chatMembers.clear()
        if (AppBackend.authState === 2) {
            let profile = {}
            let catalog = []
            try { profile = JSON.parse(AppBackend.profileJson || "{}") } catch (error) { profile = {} }
            try { catalog = JSON.parse(AppBackend.conversationsJson || "[]") } catch (error) { catalog = [] }
            const entry = catalog.find((item) => item.chatId === (requestedChatId || backendSelectedChatId))
                || catalog.find((item) => item.title === title)
            const selfName = profile.displayName || profile.userPrincipalName || profile.mail || window.tr("chat-preview.you", "Você")
            const initialsFor = function(name) { return name.split(/\s+/).filter(Boolean).slice(0, 2).map((part) => part[0]).join("").toUpperCase() || "?" }
            chatMembers.append({ displayName: selfName, role: "⟪i18n:chat-preview.you⟫", initials: initialsFor(selfName), tint: "#7772b4" })
            if (entry) {
                let members = Array.isArray(entry.members) ? entry.members : []
                if (!members.length && entry.membersJson) {
                    try { members = JSON.parse(entry.membersJson) } catch (error) { members = [] }
                }
                for (const person of members) {
                    if (!person.displayName) continue
                    chatMembers.append({ displayName: person.displayName, role: "Participante", initials: initialsFor(person.displayName), tint: "#7772b4" })
                }
                AppBackend.load_chat_members(entry.chatId)
                requestGroupAvatarMembers(entry.chatId)
            }
            return
        }
        chatMembers.append({ displayName: "Neverson Bento", role: "Organizador", initials: "NB", tint: "#52a788" })
        if (isGroupTitle(title)) {
            chatMembers.append({ displayName: "Robert Frederico Antunes Oliveira Santos", role: "Participante", initials: "RF", tint: "#55a9c8" })
            chatMembers.append({ displayName: "Rafael Ozelin", role: "Participante", initials: "RO", tint: "#27a69a" })
            chatMembers.append({ displayName: "Camila Silva Nunes", role: "Participante", initials: "CS", tint: "#7858ba" })
        } else {
            const person = title.split(/\\s+/).map((part) => part[0]).slice(0, 2).join("").toUpperCase()
            chatMembers.append({ displayName: title, role: "Participante", initials: person || "?", tint: "#7289a8" })
        }
    }
    function isGroupTitle(title) {
        for (let i = 0; i < conversations.count; ++i) if (conversations.get(i).title === title) return conversations.get(i).group
        return false
    }

    Component {
        id: meetingPrejoinComponent
        MeetingPrejoin {
            dark: window.dark
            themeVariant: window.themeChoice
            catalog: messageCatalog.catalogs[window.currentLocale()]
            transientParent: window
            onVisibleChanged: if (!visible) Qt.callLater(() => window.releaseMeetingPrejoin())
            onJoinRequested: function(cameraEnabled, microphoneEnabled, selectedAudioMode) {
            const joinWindow = window.prejoinWindow
            if (!joinWindow || !joinWindow.joinUrl) {
                if (joinWindow) joinWindow.joinIssue = "O link da reunião ainda não está disponível."
                return
            }
            const requestId = String(Date.now()) + "-" + Math.random().toString(36).slice(2, 10)
            const callWindow = window.ensureLiveMeeting()
            callWindow.meetingTitle = joinWindow.meetingTitle
            callWindow.cameraOn = cameraEnabled
            callWindow.callIssue = ""
            callWindow.callState = "starting"
            callWindow.rosterJson = "{\"participants\":{}}"
            callWindow.show()
            callWindow.raise()
            callWindow.requestActivate()
            AppBackend.join_meeting(joinWindow.joinUrl, JSON.stringify(joinWindow.meetingData || ({})), selectedAudioMode, cameraEnabled, microphoneEnabled, requestId)
            joinWindow.close()
            }
        }
    }
    Component {
        id: liveMeetingComponent
        MeetingLive {
            dark: window.dark
            themeVariant: window.themeChoice
            catalog: messageCatalog.catalogs[window.currentLocale()]
            transientParent: window
            callState: AppBackend.meetingCallState
            callIssue: window.localizeBackendIssue(AppBackend.meetingCallIssue)
            rosterJson: AppBackend.meetingCallRosterJson
            networkJson: AppBackend.meetingCallNetworkJson
            microphoneOn: AppBackend.meetingCallMicrophoneEnabled
            screenShareActive: AppBackend.meetingCallScreenShareActive
            onLeftMeeting: {
                AppBackend.leave_meeting()
                Qt.callLater(function() {
                    if (!window.liveMeeting || window.liveMeeting.visible) return
                    const closedWindow = window.liveMeeting
                    window.liveMeeting = null
                    closedWindow.destroy()
                })
            }
            onMicrophoneToggleRequested: function(enabled) { AppBackend.set_meeting_microphone_enabled(enabled) }
        }
    }
    CallsSidebar {
        id: callsSidebar
        parent: Overlay.overlay
        catalog: messageCatalog.catalogs[window.currentLocale()]
        dark: window.dark
        themeVariant: window.themeChoice
        y: appTopBar.height + 1 + conversationHeaderRow.height + 1 + (window.pinnedMessageVisible && pinnedMessages.count > 0 && messages.count > 0 ? 40 : 0)
        panelColor: designTheme.surface1
        surfaceColor: window.raised
        textColor: window.ink
        mutedColor: window.secondary
        lineColor: window.stroke
        brandColor: window.brandBright
        onAboutToHide: window.callsPaneReservation = 0
        onOpenCalendarRequested: { callsSidebar.close(); window.page = "Calendário" }
        onOpenChatRequested: function(chatTitle) { callsSidebar.close(); window.changeConversation(chatTitle); window.page = "Chat" }
        onJoinMeetingRequested: function(meetingTitle) { callsSidebar.close(); window.beginMeeting(meetingTitle) }
    }
    Component {
        id: detachedChatWindowComponent
        ChatConversationWindow {
            theme: designTheme
            catalog: messageCatalog.catalogs[window.currentLocale()]
            transientParent: window
            onOpenChatRequested: function(chatTitle) { window.openDetachedChatWindow(chatTitle) }
            onClosedForChat: function(id) { window.forgetDetachedChatWindow(id) }
            onMessagesChanged: function(title, snapshot, message) { window.acceptDetachedChatMessages(title, snapshot, message) }
        }
    }
    UserProfileDialog {
        id: userProfileDialog
        theme: designTheme
        catalog: messageCatalog.catalogs[window.currentLocale()]
        profile: window.activeUserProfile
        profileLoading: window.activeUserProfileLoading
        profileIssue: window.activeUserProfileIssue
        initialView: window.activeUserProfileView
        onClosed: {
            window.activeUserProfile = null
            window.activeUserProfileIssue = ""
            window.activeUserProfileLoading = false
        }
        onRetryRequested: if (window.activeUserProfile && window.activeUserProfile.id)
            AppBackend.load_chat_user_profile(String(window.activeUserProfile.id))
        onConversationRequested: function(chatTitle) {
            window.activeUserProfile = null
            window.changeConversation(chatTitle)
            window.page = "Chat"
        }
    }

    ListModel { id: chatSections
        ListElement { sectionId: "favorites"; title: "Favoritos"; kind: "favorites"; expanded: true; chatIdsJson: "[]" }
        ListElement { sectionId: "conversations"; title: "Conversas"; kind: "conversations"; expanded: true; chatIdsJson: "[]" }
    }
    ListModel {
        id: conversations
    }
    ListModel {
        id: teams
        ListElement { name: "Devs Sem Líderes"; description: "Produto, engenharia e ideias"; tint: "#7772b4"; archived: false; allowCreateUpdateChannels: true; allowCreatePrivateChannels: true; allowDeleteChannels: true; allowUserEditMessages: true; allowUserDeleteMessages: true }
        ListElement { name: "Produto"; description: "Experiência de produto e roadmap"; tint: "#4c9b83"; archived: false; allowCreateUpdateChannels: true; allowCreatePrivateChannels: true; allowDeleteChannels: true; allowUserEditMessages: true; allowUserDeleteMessages: true }
        ListElement { name: "Experiência do Cliente"; description: "Operações e atendimento"; tint: "#ca8950"; archived: false; allowCreateUpdateChannels: true; allowCreatePrivateChannels: true; allowDeleteChannels: true; allowUserEditMessages: true; allowUserDeleteMessages: true }
    }
    ListModel {
        id: teamChannels
        ListElement { teamName: "Devs Sem Líderes"; name: "Geral"; description: "Conversas gerais da equipe"; membershipType: "standard"; archived: false; pinned: false }
        ListElement { teamName: "Devs Sem Líderes"; name: "Anúncios"; description: "Comunicados importantes"; membershipType: "standard"; archived: false; pinned: true }
        ListElement { teamName: "Devs Sem Líderes"; name: "Hotfixes"; description: "Incidentes e correções urgentes"; membershipType: "private"; archived: false; pinned: false }
        ListElement { teamName: "Devs Sem Líderes"; name: "Planejamento"; description: "Roadmap e sprints"; membershipType: "standard"; archived: false; pinned: false }
        ListElement { teamName: "Produto"; name: "Geral"; description: "Conversas gerais da equipe"; membershipType: "standard"; archived: false; pinned: false }
        ListElement { teamName: "Produto"; name: "Roadmap"; description: "Roadmap de produto"; membershipType: "standard"; archived: false; pinned: false }
        ListElement { teamName: "Produto"; name: "Pesquisa"; description: "Pesquisa com usuários"; membershipType: "private"; archived: false; pinned: false }
        ListElement { teamName: "Experiência do Cliente"; name: "Geral"; description: "Conversas gerais da equipe"; membershipType: "standard"; archived: false; pinned: false }
        ListElement { teamName: "Experiência do Cliente"; name: "Atendimento"; description: "Operação de suporte"; membershipType: "standard"; archived: false; pinned: false }
        ListElement { teamName: "Experiência do Cliente"; name: "Feedback"; description: "Voz do cliente"; membershipType: "shared"; archived: false; pinned: false }
    }
    ListModel { id: teamMemberItems
        ListElement { teamName: "Devs Sem Líderes"; displayName: "Neverson Bento"; role: "Proprietário"; initials: "NB"; tint: "#52a788" }
        ListElement { teamName: "Devs Sem Líderes"; displayName: "Robert Frederico"; role: "Membro"; initials: "RF"; tint: "#55a9c8" }
        ListElement { teamName: "Devs Sem Líderes"; displayName: "Rafael Ozelin"; role: "Membro"; initials: "RO"; tint: "#27a69a" }
        ListElement { teamName: "Devs Sem Líderes"; displayName: "Camila Silva Nunes"; role: "Membro"; initials: "CS"; tint: "#7858ba" }
        ListElement { teamName: "Produto"; displayName: "Neverson Bento"; role: "Proprietário"; initials: "NB"; tint: "#52a788" }
        ListElement { teamName: "Produto"; displayName: "Camila Silva Nunes"; role: "Membro"; initials: "CS"; tint: "#7858ba" }
        ListElement { teamName: "Produto"; displayName: "Robert Frederico"; role: "Membro"; initials: "RF"; tint: "#55a9c8" }
        ListElement { teamName: "Experiência do Cliente"; displayName: "Neverson Bento"; role: "Proprietário"; initials: "NB"; tint: "#52a788" }
        ListElement { teamName: "Experiência do Cliente"; displayName: "Vitor Hugo Arthuzo"; role: "Membro"; initials: "VH"; tint: "#7289a8" }
        ListElement { teamName: "Experiência do Cliente"; displayName: "Natan de Souza Costa"; role: "Membro"; initials: "NS"; tint: "#bf884b" }
    }
    ListModel { id: channelMemberItems
        ListElement { teamName: "Devs Sem Líderes"; channelName: "Hotfixes"; displayName: "Neverson Bento"; role: "Proprietário"; initials: "NB"; tint: "#52a788" }
        ListElement { teamName: "Devs Sem Líderes"; channelName: "Hotfixes"; displayName: "Robert Frederico"; role: "Membro"; initials: "RF"; tint: "#55a9c8" }
        ListElement { teamName: "Produto"; channelName: "Pesquisa"; displayName: "Neverson Bento"; role: "Proprietário"; initials: "NB"; tint: "#52a788" }
        ListElement { teamName: "Produto"; channelName: "Pesquisa"; displayName: "Camila Silva Nunes"; role: "Membro"; initials: "CS"; tint: "#7858ba" }
        ListElement { teamName: "Experiência do Cliente"; channelName: "Feedback"; displayName: "Neverson Bento"; role: "Proprietário"; initials: "NB"; tint: "#52a788" }
        ListElement { teamName: "Experiência do Cliente"; channelName: "Feedback"; displayName: "Vitor Hugo Arthuzo"; role: "Membro"; initials: "VH"; tint: "#7289a8" }
    }
    ListModel { id: teamTags
        ListElement { tagId: "dev-backend"; teamName: "Devs Sem Líderes"; name: "Backend" }
        ListElement { tagId: "dev-platform"; teamName: "Devs Sem Líderes"; name: "Plataforma" }
        ListElement { tagId: "dev-oncall"; teamName: "Devs Sem Líderes"; name: "On-call" }
        ListElement { tagId: "product-design"; teamName: "Produto"; name: "Design" }
        ListElement { tagId: "cx-support"; teamName: "Experiência do Cliente"; name: "Suporte" }
    }
    ListModel { id: teamTagMembers
        ListElement { tagId: "dev-backend"; teamName: "Devs Sem Líderes"; displayName: "Robert Frederico" }
        ListElement { tagId: "dev-backend"; teamName: "Devs Sem Líderes"; displayName: "Rafael Ozelin" }
        ListElement { tagId: "dev-platform"; teamName: "Devs Sem Líderes"; displayName: "Natan de Souza Costa" }
        ListElement { tagId: "dev-oncall"; teamName: "Devs Sem Líderes"; displayName: "Neverson Bento" }
        ListElement { tagId: "product-design"; teamName: "Produto"; displayName: "Camila Silva Nunes" }
        ListElement { tagId: "cx-support"; teamName: "Experiência do Cliente"; displayName: "Vitor Hugo Arthuzo" }
    }
    ListModel {
        id: messages
        ListElement { author: "Neverson Bento"; initials: "NB"; tint: "#52a788"; time: "14:01"; date: "2026-11-09"; body: "vitor gerente, tá bem tóxico não tá??\nq q vcs tão achando??? pra mim tá nível nagasaki"; contentJson: ""; mine: true; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: ""; senderId: ""; deliveryState: "sent" }
        ListElement { author: "Robert Frederico Antunes Oliveira Santos"; initials: "RF"; tint: "#55a9c8"; time: "14:16"; date: "2026-11-09"; body: "Kkkkkkkkkkkkkkk\nCorrigindo nossos azuis"; contentJson: ""; mine: false; reaction: "😜  2"; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Rafael Ozelin"; initials: "RO"; tint: "#27a69a"; time: "14:16"; date: "2026-11-09"; body: "pagode na conta \\o/"; contentJson: ""; mine: false; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Neverson Bento"; initials: "NB"; tint: "#52a788"; time: "14:23"; date: "2026-11-09"; body: "HAHAHAHAH"; contentJson: ""; mine: true; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Robert Frederico Antunes Oliveira Santos"; initials: "RF"; tint: "#55a9c8"; time: "14:30"; date: "2026-11-09"; body: "Só até eu pagar todos os credores kkkkk"; contentJson: ""; mine: false; reaction: "😂  1"; hasAttachment: false; important: false; messageId: "mock-message-4"; createdAt: "" }
        ListElement { author: "Neverson Bento"; initials: "NB"; tint: "#52a788"; time: "15:17"; date: "2026-11-09"; body: "o meu caiu, já sumiu. paga automático kkkk"; contentJson: ""; mine: true; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Robert Frederico Antunes Oliveira Santos"; initials: "RF"; tint: "#55a9c8"; time: "15:22"; date: "2026-11-09"; body: "Demonstração: blocos de conteúdo tipados."; contentJson: "{\"blocks\":[{\"kind\":\"text\",\"text\":\"Demonstração de conteúdo tipado: \"},{\"kind\":\"mention\",\"text\":\"@Neverson Bento\",\"userId\":\"mock-user\"},{\"kind\":\"text\",\"text\":\" · confira o \"},{\"kind\":\"link\",\"text\":\"guia local\",\"url\":\"https://example.test/guia\"},{\"kind\":\"text\",\"text\":\".\"}]}"; mine: false; reaction: "👍  1"; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Neverson Bento"; initials: "NB"; tint: "#52a788"; time: "15:24"; date: "2026-11-09"; body: "Código, lista e resposta citada."; contentJson: "{\"blocks\":[{\"kind\":\"quote\",\"messageId\":\"mock-message-4\",\"senderName\":\"Robert Frederico\",\"time\":\"14:30\",\"preview\":\"Só até eu pagar todos os credores kkkkk\"},{\"kind\":\"text\",\"text\":\"Checklist local:\\n\"},{\"kind\":\"list\",\"ordered\":false,\"start\":null,\"reversed\":false,\"items\":[{\"value\":null,\"blocks\":[{\"kind\":\"text\",\"text\":\"validar build nativo\"}]},{\"value\":null,\"blocks\":[{\"kind\":\"text\",\"text\":\"revisar tokens\"}]}]},{\"kind\":\"code\",\"language\":\"rust\",\"code\":\"fn hello() {\\n    println!(\\\"olá, chat\\\");\\n}\"}]}"; mine: true; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Neverson Bento"; initials: "NB"; tint: "#52a788"; time: "15:25"; date: "2026-11-09"; body: "Syntax highlighting: JavaScript, Python e JSON."; contentJson: "{\"blocks\":[{\"kind\":\"code\",\"language\":\"javascript\",\"code\":\"const abrirImagem = (url) => ({ url, carregando: true });\\nconsole.log(abrirImagem('assets/mock/wide.svg'));\"},{\"kind\":\"code\",\"language\":\"python\",\"code\":\"def dimensoes(width, height):\\n    return min(320 / width, 240 / height, 1)\"},{\"kind\":\"code\",\"language\":\"json\",\"code\":\"{\\n  \\\"kind\\\": \\\"image\\\",\\n  \\\"alt\\\": \\\"preview\\\"\\n}\"}]}"; mine: false; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Camila Silva Nunes"; initials: "CS"; tint: "#7858ba"; time: "15:28"; date: "2026-11-09"; body: "Duas proporções de imagem em uma mensagem."; contentJson: "{\"blocks\":[{\"kind\":\"image\",\"source\":{\"kind\":\"public\",\"url\":\"assets/mock/wide.svg\"},\"url\":\"assets/mock/wide.svg\",\"alt\":\"Imagem de paisagem\",\"width\":1200,\"height\":720},{\"kind\":\"image\",\"source\":{\"kind\":\"public\",\"url\":\"assets/mock/animated.gif\"},\"url\":\"assets/mock/animated.gif\",\"alt\":\"Imagem vertical\",\"width\":640,\"height\":960}]}"; mine: false; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Neverson Bento"; initials: "NB"; tint: "#52a788"; time: "15:31"; date: "2026-11-09"; body: "Prévia de arquivo e vídeo simulados."; contentJson: "{\"blocks\":[{\"kind\":\"text\",\"text\":\"Arquivos anexados para demonstração local.\"}],\"attachments\":[{\"name\":\"planejamento.pdf\",\"contentType\":\"application/pdf\",\"path\":\"assets/mock/sample.pdf\"},{\"name\":\"demo-video.mov\",\"contentType\":\"video/quicktime\",\"path\":\"assets/mock/sample-video.mov\"},{\"name\":\"demo-audio.wav\",\"contentType\":\"audio/wav\",\"path\":\"assets/mock/sample-audio.wav\"},{\"name\":\"roadmap.xlsx\",\"contentType\":\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet\",\"size\":24576}]}"; mine: true; reaction: ""; hasAttachment: true; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Camila Silva Nunes"; initials: "CS"; tint: "#7858ba"; time: "15:33"; date: "2026-11-09"; body: "Olha essa prévia de vídeo."; contentJson: "{\"blocks\":[{\"kind\":\"text\",\"text\":\"Olha essa prévia de vídeo: \"},{\"kind\":\"link\",\"text\":\"Tour do produto\",\"url\":\"https://www.youtube.com/watch?v=demo\",\"preview\":{\"title\":\"Tour do produto\",\"description\":\"Visão geral do novo fluxo de conversas.\",\"thumbnail\":\"assets/mock/wide.svg\"}}]}"; mine: false; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Sistema"; initials: "ST"; tint: "#7772b4"; time: "15:36"; date: "2026-11-09"; body: "Reunião iniciada"; contentJson: "{\"blocks\":[{\"kind\":\"text\",\"text\":\"Reunião iniciada\"}],\"meetingEvent\":{\"kind\":\"meetingStarted\",\"detail\":\"Neverson iniciou uma reunião de demonstração.\"}}"; mine: false; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Sistema"; initials: "ST"; tint: "#7772b4"; time: "27/10 14:15"; date: "2026-10-27"; body: "Rafael Ozelin adicionou Victor de Oliveira Gonçalves ao chat."; contentJson: "{\"meetingEvent\":{\"kind\":\"chatMembership\",\"action\":\"added\"}}"; mine: false; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Sistema"; initials: "ST"; tint: "#7772b4"; time: "27/10 14:37"; date: "2026-10-27"; body: "Robert Frederico Antunes Oliveira Santos removeu Victor de Oliveira Gonçalves do chat."; contentJson: "{\"meetingEvent\":{\"kind\":\"chatMembership\",\"action\":\"removed\"}}"; mine: false; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Sistema"; initials: "ST"; tint: "#7772b4"; time: "27/10 14:59"; date: "2026-10-27"; body: "Reunião encerrada: 1h 8min 11s"; contentJson: "{\"meetingEvent\":{\"kind\":\"call\",\"detail\":{\"callEventType\":\"meeting\",\"callDuration\":\"PT1H8M11S\"}}}"; mine: false; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
        ListElement { author: "Sistema"; initials: "ST"; tint: "#7772b4"; time: "quinta-feira 14:43"; date: "2026-10-27"; body: "Neverson Bento da Silva saiu do chat."; contentJson: "{\"meetingEvent\":{\"kind\":\"chatMembership\",\"action\":\"left\"}}"; mine: false; reaction: ""; hasAttachment: false; important: false; messageId: ""; createdAt: "" }
    }
    ListModel { id: pinnedMessages; ListElement { messageIndex: 5 } }
    ListModel {
        id: savedMessages
        ListElement { author: "Robert Frederico Antunes Oliveira Santos"; chatTitle: "Somente Devs - Sem Líderes Tóxicos"; time: "14:16"; body: "Corrigindo nossos azuis" }
    }
    ListModel {
        id: mentionItems
        ListElement { author: "Robert Frederico"; chatTitle: "Somente Devs - Sem Líderes Tóxicos"; kind: "personal"; time: "14:16"; body: "@Neverson Bento, consegue revisar essa parte?"; read: false }
        ListElement { author: "Camila Silva Nunes"; chatTitle: "Devs Plataforma Desenvolvedor"; kind: "personal"; time: "Ontem"; body: "@Neverson Bento, deixei a documentação pronta."; read: false }
        ListElement { author: "Rafael Ozelin"; chatTitle: "Bank"; kind: "personal"; time: "06/11"; body: "@Neverson Bento olha esse ponto quando puder."; read: true }
    }
    ListModel {
        id: sharedFiles
        ListElement { fileName: "Proposta de arquitetura.pdf"; sender: "Robert Frederico"; date: "Hoje, 14:16"; category: "PDF" }
        ListElement { fileName: "sprint-42-planejamento.xlsx"; sender: "Rafael Ozelin"; date: "Ontem, 16:02"; category: "Excel" }
        ListElement { fileName: "Captura de tela 2026-11-09.png"; sender: "Neverson Bento"; date: "9 de nov."; category: "Imagem" }
        ListElement { fileName: "notas-da-reuniao.docx"; sender: "Camila Silva"; date: "6 de nov."; category: "Word" }
    }
    ListModel { id: globalSearchMessages }
    ListModel { id: calendarSearchResults }
    ListModel {
        id: searchRecentConversations
        ListElement { title: "Reunião com Neverson Bento da Silva"; preview: "Neverson: Neverson Bento da Silva nomeou a reunião Reunião com Neverson Bento da..."; date: "06/12" }
        ListElement { title: "Reunião com Neverson Bento da Silva"; preview: "Neverson: Neverson Bento da Silva nomeou a reunião Reunião com Neverson Bento da..."; date: "06/12" }
        ListElement { title: "Reunião com Neverson Bento da Silva"; preview: "Neverson: Neverson Bento da Silva nomeou a reunião Reunião com Neverson Bento da..."; date: "06/12" }
    }
    ListModel {
        id: directoryPeople
        ListElement { displayName: "Neverson Bento"; role: "Engenharia de software"; initials: "NB"; tint: "#52a788" }
        ListElement { displayName: "Rafael Ozelin"; role: "Desenvolvedor de software"; initials: "RO"; tint: "#27a69a" }
        ListElement { displayName: "Vitor Hugo Arthuzo"; role: "Gerente de engenharia"; initials: "VH"; tint: "#7289a8" }
        ListElement { displayName: "Camila Silva Nunes"; role: "Design de produto"; initials: "CS"; tint: "#7858ba" }
        ListElement { displayName: "Robert Frederico"; role: "Arquiteto de soluções"; initials: "RF"; tint: "#55a9c8" }
        ListElement { displayName: "Natan de Souza Costa"; role: "Engenharia de plataforma"; initials: "NS"; tint: "#bf884b" }
    }
    ListModel {
        id: teamPosts
        ListElement { postId: "arch-proposal"; teamName: "Devs Sem Líderes"; channelName: "Geral"; author: "Robert Frederico"; initials: "RF"; time: "Hoje, 14:16"; body: "Pessoal, subi a proposta de arquitetura para revisarmos antes da próxima sprint."; reactions: "👍 3"; replies: "2 respostas"; important: false }
        ListElement { postId: "flow-docs"; teamName: "Devs Sem Líderes"; channelName: "Geral"; author: "Camila Silva"; initials: "CS"; time: "Hoje, 11:42"; body: "A documentação do fluxo novo está pronta. Podem deixar comentários por aqui."; reactions: "❤️ 2"; replies: "4 respostas"; important: false }
        ListElement { postId: "planning-note"; teamName: "Devs Sem Líderes"; channelName: "Planejamento"; author: "Neverson Bento"; initials: "NB"; time: "Ontem, 16:08"; body: "Obrigado pelo alinhamento de hoje! Vou consolidar as decisões no planejamento."; reactions: "👏 1"; replies: "1 resposta"; important: false }
    }
    ListModel { id: teamPostReplies
        ListElement { postId: "arch-proposal"; author: "Camila Silva Nunes"; initials: "CS"; time: "14:22"; body: "Já deixei alguns comentários na seção de dados."; reaction: "👍 1" }
        ListElement { postId: "arch-proposal"; author: "Neverson Bento"; initials: "NB"; time: "14:28"; body: "Vou revisar hoje à tarde."; reaction: "" }
        ListElement { postId: "flow-docs"; author: "Robert Frederico"; initials: "RF"; time: "12:05"; body: "A parte de autenticação ficou bem clara."; reaction: "❤️ 1" }
        ListElement { postId: "planning-note"; author: "Rafael Ozelin"; initials: "RO"; time: "Ontem, 16:14"; body: "Perfeito, obrigado!"; reaction: "" }
    }
    ListModel {
        id: chatMembers
        ListElement { displayName: "Neverson Bento"; role: "Organizador"; initials: "NB"; tint: "#52a788" }
        ListElement { displayName: "Robert Frederico Antunes Oliveira Santos"; role: "Participante"; initials: "RF"; tint: "#55a9c8" }
        ListElement { displayName: "Rafael Ozelin"; role: "Participante"; initials: "RO"; tint: "#27a69a" }
        ListElement { displayName: "Camila Silva Nunes"; role: "Participante"; initials: "CS"; tint: "#7858ba" }
    }
    ListModel {
        id: chatWebsiteTabs
        ListElement { appName: "Quadro de tarefas"; siteUrl: "https://example.test/board"; appType: "Site" }
        ListElement { appName: "Notas da equipe"; siteUrl: "https://example.test/notes"; appType: "Site" }
    }
    ListModel { id: events }

    Shortcut { sequence: "Ctrl+E"; onActivated: appTopBar.focusSearch() }
    Shortcut { sequence: "Meta+E"; onActivated: appTopBar.focusSearch() }
    Shortcut { sequence: "Ctrl+F"; onActivated: { searchDrawer.open(); conversationSearchField.forceActiveFocus() } }
    Shortcut { sequence: "Meta+F"; onActivated: { searchDrawer.open(); conversationSearchField.forceActiveFocus() } }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        AppTopBar {
            id: appTopBar
            theme: designTheme
            dark: window.dark
            currentUserPhoto: window.currentUserPhoto
            currentUserInitials: window.currentUserInitials
            currentUserPresence: window.currentUserPresence
            showCurrentUserPresence: AppBackend.authState === 2 && window.currentUserId.length > 0
            hostWindow: window
            chrome: windowChrome
            translate: function(key, fallback) { return window.tr(key, fallback) }
            onSearchChanged: function(value) { window.searchText = value; if (appTopBar.searchActive && value.trim().length) { window.refreshSearchIndex(); searchFlyout.open() } }
            onSearchFocused: { window.refreshSearchIndex(); searchFlyout.open() }
            onSearchAccepted: { globalSearchCategory = flyoutSearchCategory; page = "Buscar"; searchFlyout.close() }
            onSearchDismissed: searchFlyout.close()
            onProfileRequested: window.showProfile = !window.showProfile
        }
        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: window.stroke }
        RowLayout {
            Layout.fillWidth: true; Layout.fillHeight: true; spacing: 0
            AppRail {
                // Keep the native rail one point narrower than Tauri, and
                // contracts to 56 px below 900 px of window width.
                Layout.preferredWidth: window.width < 900 ? 56 : 66
                Layout.fillHeight: true
                theme: designTheme
                translate: function(key, fallback, values) { return window.tr(key, fallback, values) }
                labelFor: function(name) { return window.railLabel(name) }
                page: window.page
                dark: window.dark
                onNavigateRequested: function(destination) { window.page = destination }
                onExternalRequested: function(service) { window.serviceNotice = service; serviceInfo.open() }
            }
            // Chat and team navigation panel
            Rectangle {
                visible: ["Chat", "Equipes"].includes(window.page)
                Layout.preferredWidth: visible ? window.chatListWidth : 0; Layout.minimumWidth: 0; Layout.fillHeight: true; color: window.panel
                ColumnLayout {
                    anchors.fill: parent; spacing: 0
                    Item {
                        Layout.fillWidth: true
                        Layout.preferredHeight: window.page === "Chat" ? 60 : 55
                        Rectangle { anchors.fill: parent; color: window.page === "Chat" ? designTheme.chatListHeaderBackground : "transparent" }
                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: window.page === "Chat" ? 12 : 16
                            anchors.rightMargin: 10
                            spacing: 3
                                Text { text: window.page === "Equipes" ? "Equipes" : "Chat"; color: window.ink; font.pixelSize: window.page === "Chat" ? 17 : 19; font.weight: Font.DemiBold; font.letterSpacing: window.page === "Chat" ? -0.68 : 0; Layout.fillWidth: true }
                        ToolButton { visible: window.page !== "Chat"; icon.source: "assets/fluent/AddRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 18; icon.height: 18; display: AbstractButton.IconOnly; onClicked: teamManagementDialogs.openCreateTeam(); palette.buttonText: window.secondary }
                        ToolButton { visible: window.page !== "Chat"; icon.source: "assets/fluent/MoreHorizontalRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 18; icon.height: 18; display: AbstractButton.IconOnly; onClicked: navMenu.open(); palette.buttonText: window.secondary }
                        ToolButton { visible: window.page === "Chat"; background: null; icon.source: "assets/fluent/ArrowClockwiseRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 16; icon.height: 16; display: AbstractButton.IconOnly; palette.buttonText: window.secondary; ToolTip.text: window.tr("chat-list.refresh", "Atualizar conversas"); ToolTip.visible: hovered }
                        ToolButton { visible: window.page === "Chat"; background: null; icon.source: "assets/fluent/FilterRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 18; icon.height: 18; display: AbstractButton.IconOnly; palette.buttonText: window.secondary; ToolTip.text: window.tr("chat-list.filter", "Filtrar chats"); ToolTip.visible: hovered }
                        ToolButton { visible: window.page === "Chat"; background: null; icon.source: "assets/fluent/AddCircleRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 18; icon.height: 18; display: AbstractButton.IconOnly; onClicked: newItemDialog.open(); palette.buttonText: window.secondary; ToolTip.text: window.tr("chat-list.newMessage", "Nova mensagem"); ToolTip.visible: hovered }
                        }
                    }
                    RowLayout { visible: window.page === "Equipes"; Layout.fillWidth: true; Layout.preferredHeight: 42; Layout.leftMargin: 13; Layout.rightMargin: 13; spacing: 7
                        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 29; radius: 5; color: designTheme.chatSearchBackground
                            RowLayout { anchors.fill: parent; anchors.leftMargin: 8
                                FluentIcon { name: "SearchRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 16 }
                                TextField { id: listFilter; placeholderText: window.page === "Equipes" ? "Buscar equipes" : "Buscar chats"; color: window.ink; placeholderTextColor: window.secondary; font.pixelSize: 11; background: null; Layout.fillWidth: true; selectByMouse: true }
                            }
                        }
                        ToolButton { icon.source: "assets/fluent/FilterRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 17; icon.height: 17; display: AbstractButton.IconOnly; palette.buttonText: window.secondary }
                    }
                    Rectangle { visible: window.page === "Chat"; Layout.fillWidth: true; Layout.preferredHeight: 1; color: window.stroke }
                    RowLayout { visible: window.page === "Chat"; Layout.fillWidth: true; Layout.preferredHeight: 30; Layout.topMargin: 8; Layout.leftMargin: 13; Layout.rightMargin: 9; spacing: 7
                        Repeater { model: [{key:"unread",label:window.tr("chat-list.unread","Não lido")},{key:"chats",label:window.tr("chat-list.chats","Chats")},{key:"meetings",label:window.tr("chat-list.meetings","Reuniões")}] 
                            delegate: Rectangle { required property var modelData; height: 29; implicitWidth: filterLabel.implicitWidth + 20; radius: 8; Layout.alignment: Qt.AlignTop
                                color: window.chatFilter === modelData.key ? window.brand : "transparent"
                                border.color: window.chatFilter === modelData.key ? window.brand : window.stroke
                                Text { id: filterLabel; anchors.centerIn: parent; text: modelData.label; color: window.chatFilter === modelData.key ? "white" : window.secondary; font.pixelSize: 11 }
                                MouseArea { anchors.fill: parent; onClicked: {
                                    window.chatFilter = modelData.key
                                    if (modelData.key === "unread") window.refreshUnreadChatStates()
                                } }
                            }
                        }
                    }
                    RowLayout { visible: window.page === "Equipes"; Layout.fillWidth: true; Layout.preferredHeight: 37; Layout.leftMargin: 15
                        Text { text: window.tr("team-sidebar.teams", "Seus times"); color: window.secondary; font.pixelSize: 11; Layout.fillWidth: true }
                        ToolButton { icon.source: "assets/fluent/AddRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 16; icon.height: 16; display: AbstractButton.IconOnly; onClicked: teamManagementDialogs.openCreateTeam(); palette.buttonText: window.secondary; ToolTip.text: window.tr("team-sidebar.createTeam", "Criar uma equipe"); ToolTip.visible: hovered }
                    }
                    ChatList {
                        id: chatList
                        visible: window.page !== "Equipes"
                        Layout.fillWidth: true; Layout.fillHeight: true
                        theme: designTheme; model: conversations; sectionsModel: chatSections; selectedChat: window.selectedChat; selectedChatIdOverride: window.backendSelectedChatId
                        hasMoreData: AppBackend.hasMoreChats
                        sectionSaving: AppBackend.chatSectionsSaving
                        sectionIssue: window.localizeBackendIssue(AppBackend.chatSectionsIssue)
                        catalog: messageCatalog.catalogs[window.currentLocale()]
                        emptyStateText: window.localizeBackendIssue(AppBackend.startupError)
                        profiles: AppBackend.authState === 2 ? window.chatProfiles : ChatListMockData.profiles
                        customAvatars: window.chatCustomAvatars
                        currentUserId: window.currentUserId
                        showChatPreviews: window.showChatPreviews
                        collapsed: window.chatSectionsCollapsed
                        filterText: listFilter.text; filterMode: window.chatFilter
                        openMentions: function() { mentionsDialog.open() }
                        openSavedMessages: function() { savedMessagesDialog.open() }
                        sectionTitle: function(sectionId) { return window.chatSectionTitle(sectionId) }
                        openChat: function(title, chatId) { window.changeConversation(title, chatId); window.page = "Chat" }
                        onLoadMoreRequested: {
                            AppBackend.load_more_chats()
                            if (window.chatFilter === "unread") window.refreshUnreadChatStates()
                        }
                        onSectionChangeRequested: function(change) { AppBackend.change_chat_sections(JSON.stringify(change)) }
                        onProfileDetailsRequested: function(profile, view) { window.openUserProfile(profile, view) }
                        openContextMenu: function(title, x, y) { window.openChatContext(title, x, y) }
                        onGroupAvatarMembersRequested: function(chatId) { window.requestGroupAvatarMembers(chatId) }
                    }
                    ColumnLayout { visible: window.page === "Equipes"; Layout.fillWidth: true; Layout.fillHeight: true; Layout.leftMargin: 9; Layout.rightMargin: 9; spacing: 5
                        Repeater { model: teams
                            delegate: ColumnLayout { required property string name; required property string tint; required property string description; required property bool archived; property bool teamExpanded: window.collapsedTeamNames[name] !== true; Layout.fillWidth: true; spacing: 1
                                property bool matchesTeamQuery: listFilter.text.trim().length === 0 || name.toLocaleLowerCase().includes(listFilter.text.trim().toLocaleLowerCase()) || window.teamChannelItems(name).some((channel) => channel.name.toLocaleLowerCase().includes(listFilter.text.trim().toLocaleLowerCase()))
                                visible: matchesTeamQuery
                                Rectangle { Layout.fillWidth: true; height: 36; radius: 4; color: teamItem.containsMouse ? window.raised : "transparent"
                                    RowLayout { anchors.fill: parent; anchors.leftMargin: 9; spacing: 8
                                        FluentIcon { name: teamExpanded ? "ChevronDownRegular" : "ChevronRightRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 13 }
                                        Rectangle { width: 21; height: 21; radius: 5; color: tint; Text { anchors.centerIn: parent; text: name.slice(0,1); color: "white"; font.pixelSize: 10; font.bold: true } }
                                        Text { text: name + (archived ? " · Arquivada" : ""); color: archived ? window.secondary : window.ink; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                                    }
                                    MouseArea { id: teamItem; anchors.fill: parent; hoverEnabled: true; onClicked: { window.page = "Equipes"; window.selectedTeamName = name; window.selectedTeamDescription = description; window.selectedTeamChannel = "Geral"; window.toggleTeamExpanded(name) } }
                                }
                                Repeater { visible: teamExpanded; model: window.teamChannelItems(name)
                                        delegate: Rectangle { required property var modelData; property string channelName: modelData.name; property bool matchesChannelQuery: listFilter.text.trim().length === 0 || channelName.toLocaleLowerCase().includes(listFilter.text.trim().toLocaleLowerCase()); visible: matchesChannelQuery; Layout.fillWidth: true; height: visible ? 29 : 0; radius: 4; color: selectedTeamName === name && selectedTeamChannel === channelName ? window.raised : teamChannel.containsMouse ? window.raised : "transparent"
                                        RowLayout { anchors.fill: parent; anchors.leftMargin: 36; anchors.rightMargin: 7; spacing: 5
                                            FluentIcon { name: modelData.pinned ? "PinFilled" : "NumberSymbolRegular"; tone: modelData.pinned ? "brand" : window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 12 }
                                            Text { text: channelName + (modelData.archived ? " · arquivado" : ""); color: modelData.archived ? window.secondary : selectedTeamName === name && selectedTeamChannel === channelName ? window.ink : window.secondary; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                                            FluentIcon { visible: modelData.membershipType !== "standard"; name: modelData.membershipType === "private" ? "LockClosedRegular" : "ShareAndroidRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 11 }
                                        }
                                        MouseArea { id: teamChannel; anchors.fill: parent; hoverEnabled: true; onClicked: { window.page = "Equipes"; window.selectedTeamName = name; window.selectedTeamDescription = description; window.selectedTeamChannel = channelName } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Item {
                id: chatListDivider
                visible: ["Chat", "Equipes"].includes(window.page)
                Layout.preferredWidth: visible ? 1 : 0; Layout.minimumWidth: 0; Layout.fillHeight: true
                Rectangle {
                    id: dividerLine
                    anchors.fill: parent
                    color: dividerMouse.containsMouse || dividerMouse.pressed ? designTheme.brandBright : window.stroke
                    Behavior on color { ColorAnimation { duration: 120 } }
                }
                Rectangle {
                    width: 9; anchors.top: parent.top; anchors.bottom: parent.bottom
                    anchors.horizontalCenter: parent.horizontalCenter
                    color: "transparent"
                    MouseArea {
                        id: dividerMouse
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.SizeHorCursor
                        preventStealing: true
                        property bool resizing: false
                        onPressed: function(mouse) {
                            resizing = true
                            window.resizeStartWidth = window.chatListWidth
                            window.resizeStartGlobalX = mapToGlobal(mouse.x, mouse.y).x
                        }
                        onPositionChanged: function(mouse) {
                            if (!pressed || !resizing) return
                            const globalX = mapToGlobal(mouse.x, mouse.y).x
                            window.chatListWidth = Math.max(280, Math.min(500, window.resizeStartWidth + globalX - window.resizeStartGlobalX))
                        }
                        onReleased: resizing = false
                        onCanceled: resizing = false
                        onDoubleClicked: window.chatListWidth = 353
                    }
                }
            }

            // Main working area
            Item {
                Layout.fillWidth: true; Layout.fillHeight: true
                StackLayout {
                    id: mainPages
                    anchors.fill: parent; currentIndex: ["Chat", "Equipes", "Calendário", "Buscar", "Configurações"].indexOf(window.page)
                    Rectangle { // Chat
                        color: designTheme.surface1
                        ColumnLayout { anchors.fill: parent; spacing: 0
                            RowLayout { id: conversationHeaderRow; Layout.fillWidth: true; Layout.preferredHeight: 60; Layout.minimumHeight: 60; Layout.maximumHeight: 60; Layout.leftMargin: 12; Layout.rightMargin: 16; spacing: 12
                                Rectangle { id: conversationHeaderAvatar; Layout.preferredWidth: designTheme.conversationAvatarSize; Layout.preferredHeight: designTheme.conversationAvatarSize; Layout.alignment: Qt.AlignVCenter; radius: designTheme.conversationAvatarSize / 2; color: window.selectedChatTint()
                                    Text { anchors.centerIn: parent; text: window.selectedChat.length ? window.localizeBackendText(window.selectedChat).trim().split(/\s+/).slice(0, 2).map((part) => part[0]).join("").toUpperCase() : ""; color: "white"; font.pixelSize: 14; font.weight: Font.DemiBold }
                                }
                                Text { id: conversationHeaderTitle; text: window.localizeBackendText(window.selectedChat); color: window.ink; font.pixelSize: 16; font.weight: Font.DemiBold; lineHeight: 20; wrapMode: Text.NoWrap; elide: Text.ElideRight; height: 20; Layout.preferredHeight: 20; Layout.minimumHeight: 20; Layout.maximumHeight: 20; Layout.maximumWidth: 320; Layout.minimumWidth: 36; Layout.fillWidth: false; Layout.alignment: Qt.AlignVCenter }
                                ToolButton { visible: window.isGroupConversation(); implicitWidth: 24; implicitHeight: 24; padding: 0; Layout.alignment: Qt.AlignVCenter; background: Rectangle { radius: 6; color: parent.hovered ? designTheme.surface2 : "transparent" } display: AbstractButton.IconOnly; palette.buttonText: window.secondary; contentItem: FluentGlyph { glyph: "\uE837"; iconFontFamily: fluentIconFont.name; iconPixelSize: 13; iconColor: parent.palette.buttonText } ToolTip.text: window.tr("chat-list.renameGroup", "Renomear grupo"); ToolTip.visible: hovered; onClicked: { renameChatName.text = window.selectedChat; renameChatDialog.open() } }
                                RowLayout { id: conversationHeaderTabs; Layout.alignment: Qt.AlignVCenter; Layout.preferredHeight: 60; spacing: 2
                                    Repeater { model: [{key:"chat",label:window.tr("chat-list.chat","Chat")},{key:"shared",label:window.tr("chat-list.shared","Compartilhado")},{key:"apps",label:window.tr("chat-list.apps","Apps")}] 
                                        delegate: Item { required property var modelData; implicitWidth: tabText.implicitWidth + 20; implicitHeight: 60
                                            Text { id: tabText; anchors.centerIn: parent; text: modelData.label; color: window.selectedTab === modelData.key ? window.ink : window.secondary; font.pixelSize: 12; font.weight: Font.Medium }
                                            Rectangle { anchors.bottom: parent.bottom; anchors.left: parent.left; anchors.right: parent.right; height: 3; radius: 1.5; color: window.selectedTab === modelData.key ? designTheme.brand : "transparent" }
                                            MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: window.selectedTab = modelData.key }
                                        }
                                    }
                                    ToolButton { implicitWidth: 32; implicitHeight: 32; padding: 0; background: Rectangle { radius: 6; color: parent.hovered ? designTheme.surface2 : "transparent" } display: AbstractButton.IconOnly; palette.buttonText: window.secondary; contentItem: FluentGlyph { glyph: "\uE00D"; iconFontFamily: fluentIconFont.name; iconPixelSize: 17; iconColor: parent.palette.buttonText } ToolTip.text: window.tr("chat-tabs.addTab", "Adicionar uma guia"); ToolTip.visible: hovered; onClicked: { window.selectedTab = "apps"; window.addChatSiteOpen = true } }
                                }
                                Item { Layout.fillWidth: true; Layout.preferredHeight: 1 }
                                RowLayout { Layout.alignment: Qt.AlignVCenter; spacing: 2
                                    ToolButton {
                                        visible: window.width >= 700
                                        implicitWidth: 32; implicitHeight: 32; padding: 0
                                        background: Rectangle { radius: 6; color: parent.hovered ? designTheme.surface2 : "transparent" }
                                        display: AbstractButton.IconOnly
                                        contentItem: FluentIcon { name: "CalendarMonthRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 18 }
                                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                                        Accessible.name: window.tr("meeting.openCalendar", "Abrir calendário")
                                        ToolTip.text: window.tr("meeting.openCalendar", "Abrir calendário"); ToolTip.visible: hovered
                                        onClicked: window.page = "Calendário"
                                    }
                                    ToolButton {
                                        visible: window.width >= 580
                                        implicitWidth: 32; implicitHeight: 32; padding: 0
                                        background: Rectangle { radius: 6; color: parent.hovered ? designTheme.surface2 : "transparent" }
                                        display: AbstractButton.IconOnly
                                        contentItem: FluentIcon { name: "PersonAddRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 18 }
                                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                                        Accessible.name: window.tr("chat-list.participants", "Participantes")
                                        ToolTip.text: window.tr("chat-list.participants", "Participantes"); ToolTip.visible: hovered
                                        onClicked: chatMembersDialog.open()
                                    }
                                    ToolButton {
                                        visible: window.width >= 430
                                        implicitWidth: 32; implicitHeight: 32; padding: 0
                                        background: Rectangle { radius: 6; color: parent.hovered ? designTheme.surface2 : "transparent" }
                                        display: AbstractButton.IconOnly
                                        contentItem: FluentIcon { name: "SearchRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 18 }
                                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                                        Accessible.name: window.tr("chat-list.searchThisConversation", "Buscar nesta conversa")
                                        ToolTip.text: window.tr("chat-list.searchThisConversation", "Buscar nesta conversa"); ToolTip.visible: hovered
                                        onClicked: { searchDrawer.open(); conversationSearchField.forceActiveFocus() }
                                    }
                                    ToolButton {
                                        visible: window.width >= 760
                                        implicitWidth: 32; implicitHeight: 32; padding: 0
                                        background: Rectangle { radius: 6; color: parent.hovered ? designTheme.surface2 : "transparent" }
                                        display: AbstractButton.IconOnly
                                        contentItem: FluentIcon { name: callsSidebar.visible ? "PanelRightContractRegular" : "PanelRightExpandRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 18 }
                                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                                        palette.buttonText: callsSidebar.visible ? window.brandBright : window.secondary
                                        Accessible.name: callsSidebar.visible ? window.tr("chat-screen-labels.collapseCallPanel", "Fechar painel de chamadas") : window.tr("chat-screen-labels.expandCallPanel", "Abrir painel de chamadas")
                                        Accessible.pressed: callsSidebar.visible
                                        ToolTip.text: callsSidebar.visible ? "Fechar painel de chamadas" : "Abrir painel de chamadas"; ToolTip.visible: hovered
                                        onClicked: callsSidebar.visible ? callsSidebar.close() : window.openCallsPane()
                                    }
                                    ToolButton {
                                        implicitWidth: 32; implicitHeight: 32; padding: 0
                                        background: Rectangle { radius: 6; color: parent.hovered ? designTheme.surface2 : "transparent" }
                                        display: AbstractButton.IconOnly
                                        contentItem: FluentIcon { name: "MoreHorizontalRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 18 }
                                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                                        Accessible.name: window.tr("chat-screen-labels.conversationActions", "Ações da conversa")
                                        ToolTip.text: window.tr("chat-screen-labels.conversationActions", "Ações da conversa"); ToolTip.visible: hovered
                                        onClicked: chatMenu.open()
                                    }
                                }
                            }
                            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: window.stroke }
                            Rectangle { visible: window.pinnedMessageVisible && pinnedMessages.count > 0 && messages.count > 0; Layout.fillWidth: true; Layout.preferredHeight: 40; color: designTheme.chatPinnedBackground; border.width: 0
                                RowLayout { anchors.fill: parent; anchors.leftMargin: 12; anchors.rightMargin: 12; spacing: 4
                                    FluentIcon { name: "PinRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 14 }
                                    Text { text: window.pinnedMessageIndex >= 0 && window.pinnedMessageIndex < messages.count ? messages.get(window.pinnedMessageIndex).author : ""; color: designTheme.chatPinnedText; font.pixelSize: 12; font.weight: Font.DemiBold }
                                    Text { Layout.fillWidth: true; text: window.pinnedMessageIndex >= 0 && window.pinnedMessageIndex < messages.count ? messages.get(window.pinnedMessageIndex).body : "Mensagem indisponível"; color: designTheme.chatPinnedText; font.pixelSize: 12; elide: Text.ElideRight }
                                    ToolButton {
                                        implicitWidth: 32; implicitHeight: 32; padding: 0
                                        background: Rectangle { radius: 6; color: parent.hovered ? designTheme.chatMenuBackground : "transparent" }
                                        contentItem: FluentGlyph { glyph: "\uF34C"; iconFontFamily: fluentIconFont.name; iconPixelSize: 15; iconColor: parent.palette.buttonText }
                                        display: AbstractButton.IconOnly; palette.buttonText: window.secondary
                                        ToolTip.text: window.tr("message-dialog.pinnedTitle", "Ver mensagens fixadas"); ToolTip.visible: hovered
                                        onClicked: pinnedMessagesPopup.open()
                                    }
                                    ToolButton {
                                        implicitWidth: 32; implicitHeight: 32; padding: 0
                                        background: Rectangle { radius: 6; color: parent.hovered ? designTheme.chatMenuBackground : "transparent" }
                                        contentItem: FluentGlyph { glyph: "\uEC72"; iconFontFamily: fluentIconFont.name; iconPixelSize: 17; iconColor: parent.palette.buttonText }
                                        display: AbstractButton.IconOnly; palette.buttonText: window.secondary
                                        onClicked: pinnedActions.open()
                                    }
                                }
                                TapHandler { onTapped: messageList.positionViewAtIndex(window.pinnedMessageIndex, ListView.Center) }
                            }
                            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: window.stroke }
                            Item { Layout.fillWidth: true; Layout.fillHeight: true; Layout.rightMargin: window.callsPaneReservation
                                ListView {
                                    id: messageList
                                    anchors.fill: parent
                                    anchors.leftMargin: designTheme.chatMessageRailInset(parent.width)
                                    anchors.rightMargin: designTheme.chatMessageRailInset(parent.width)
                                    anchors.topMargin: 8
                                    anchors.bottomMargin: 12
                                    spacing: 0
                                    clip: true
                                    model: messages
                                    visible: window.selectedTab === "chat"
                                    verticalLayoutDirection: ListView.TopToBottom
                                    onDraggingChanged: if (dragging) { window.messageListOlderPageArmed = true; window.messageListNewerPageArmed = true }
                                    WheelHandler {
                                        onWheel: function(event) {
                                            window.messageListOlderPageArmed = true
                                                window.messageListNewerPageArmed = true
                                                Qt.callLater(() => { window.requestOlderMessagesIfNeeded(); window.requestNewerMessagesIfNeeded() })
                                            event.accepted = false
                                        }
                                    }
                                    onContentYChanged: { window.requestOlderMessagesIfNeeded(); window.requestNewerMessagesIfNeeded() }
                                    delegate: Item { id: messageDelegate; required property int index; required property string messageId; required property string createdAt; property string senderId: ""; readonly property int messageIndex: index; required property string author; required property string initials; required property string tint; required property string time; required property string body; required property string contentJson; required property bool mine; required property string reaction; required property bool hasAttachment; required property bool important
                                        readonly property bool systemEventVisible: window.isGroupConversation() && window.messageMeetingEvent(index) !== null
                                        z: messageHover.hovered ? 100 : 0
                                        width: messageList.width; height: (systemEventVisible ? systemEventRow.implicitHeight + 4 : messageRow.implicitHeight) + window.messageRowGap(index)
                                        HoverHandler { id: messageHover; margin: 44 }
                                        RowLayout { id: systemEventRow; visible: messageDelegate.systemEventVisible; anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top; anchors.topMargin: 2; spacing: 8
                                            Item { Layout.preferredWidth: 30; Layout.minimumWidth: 30; Layout.maximumWidth: 30; Layout.preferredHeight: eventIcon.implicitHeight
                                                FluentIcon { id: eventIcon; anchors.centerIn: parent; name: window.messageEventIcon(messageDelegate.index); tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 14 }
                                            }
                                            Text { text: messageDelegate.time; color: designTheme.chatEventText; font.family: designTheme.chatFontFamily; font.pixelSize: 11; font.weight: Font.Normal; lineHeight: 15; lineHeightMode: Text.FixedHeight; Layout.alignment: Qt.AlignVCenter }
                                            Text { text: messageDelegate.body; color: designTheme.chatEventText; font.family: designTheme.chatFontFamily; font.pixelSize: 11; font.weight: Font.Normal; lineHeight: 15; lineHeightMode: Text.FixedHeight; wrapMode: Text.Wrap; Layout.fillWidth: true; Layout.alignment: Qt.AlignVCenter }
                                        }
                                        RowLayout { id: messageRow; anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top; spacing: 9
                                            visible: !messageDelegate.systemEventVisible
                                            Item { id: incomingAvatar; visible: !mine; opacity: window.messageContinuesPrevious(index) ? 0 : 1; Layout.alignment: Qt.AlignTop; Layout.topMargin: window.messageContinuesPrevious(index) ? 0 : messageHeader.implicitHeight + messageColumn.spacing; Layout.preferredWidth: 30; Layout.minimumWidth: 30; Layout.maximumWidth: 30; Layout.preferredHeight: 30
                                                layer.enabled: true; layer.smooth: true; layer.textureSize: Qt.size(Math.ceil(width * Screen.devicePixelRatio), Math.ceil(height * Screen.devicePixelRatio)); layer.samplerName: "source"; layer.effect: CircularAvatarEffect {}
                                                Rectangle { anchors.fill: parent; radius: width / 2; color: tint; antialiasing: true
                                                    Text { anchors.centerIn: parent; text: initials; color: "white"; font.pixelSize: 9; font.bold: true; visible: !senderPhoto.visible || senderPhoto.status !== Image.Ready }
                                                }
                                                Image { id: senderPhoto; anchors.fill: parent; source: { const profile = window.chatProfileForUser(messageDelegate.senderId); return profile ? String(profile.photo || "") : "" } visible: source.length > 0; asynchronous: true; cache: true; fillMode: Image.PreserveAspectCrop; smooth: true }
                                            }
                                            Item { id: outgoingSpacer; visible: mine; Layout.fillWidth: true }
                                            ColumnLayout { id: messageColumn; Layout.maximumWidth: Math.min(messageList.width * designTheme.chatMessageBubbleMaxWidthRatio, 800); spacing: 2
                                                RowLayout { id: messageHeader; visible: !mine && !window.messageContinuesPrevious(index); spacing: 6
                                                    Text { text: window.localizeBackendText(author); color: window.ink; font.family: designTheme.chatFontFamily; font.pixelSize: designTheme.chatSenderSize; font.weight: Font.Normal; lineHeight: 16; lineHeightMode: Text.FixedHeight }
                                                    Text { text: time; color: window.secondary; font.family: designTheme.chatFontFamily; font.pixelSize: designTheme.chatMetaSize; font.weight: Font.Normal; lineHeight: 16; lineHeightMode: Text.FixedHeight }
                                                }
                                                Text { visible: window.showOutgoingMessageTime(index); text: time; color: window.secondary; font.family: designTheme.chatFontFamily; font.pixelSize: designTheme.chatMetaSize; lineHeight: 16; lineHeightMode: Text.FixedHeight; Layout.alignment: Qt.AlignRight }
                                                Item { id: messageBubbleGroup; implicitWidth: Math.min(Math.max(contentView.implicitWidth + (contentView.mediaOnly ? 0 : 30), hasAttachment && !contentView.mediaOnly ? 230 : 0), messageList.width * designTheme.chatMessageBubbleMaxWidthRatio, 800); Layout.maximumWidth: Math.min(messageList.width * designTheme.chatMessageBubbleMaxWidthRatio, 800); Layout.preferredHeight: bubble.implicitHeight; Layout.alignment: mine ? Qt.AlignRight : Qt.AlignLeft
                                                    // Native Teams measures 36px for one line and 56px for two at this scale: 20px per line plus 16px of vertical inset.
                                                    Rectangle { id: bubble; anchors.fill: parent; implicitWidth: Math.min(Math.max(contentView.implicitWidth + (contentView.mediaOnly ? 0 : 30), hasAttachment && !contentView.mediaOnly ? 230 : 0), messageList.width * designTheme.chatMessageBubbleMaxWidthRatio, 800); implicitHeight: contentView.implicitHeight + (contentView.mediaOnly ? 0 : 16); radius: contentView.mediaOnly ? 0 : 6; topLeftRadius: !mine || contentView.mediaOnly ? 0 : 6; topRightRadius: mine || contentView.mediaOnly ? 0 : 6; bottomLeftRadius: contentView.mediaOnly ? 0 : 6; bottomRightRadius: contentView.mediaOnly ? 0 : mine && window.messageContinuesNext(index) ? 0 : 6; color: contentView.mediaOnly ? "transparent" : mine ? designTheme.messageOutgoing : designTheme.messageIncoming; border.color: !contentView.mediaOnly && important ? designTheme.warningBorder : "transparent"
                                                        MessageContentView { id: contentView; anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top; anchors.leftMargin: mediaOnly ? 0 : 15; anchors.rightMargin: mediaOnly ? 0 : 15; anchors.topMargin: mediaOnly ? 0 : 6; width: parent.width - (mediaOnly ? 0 : 30); contentJson: messageDelegate.contentJson; fallbackText: messageDelegate.body; messageChatId: window.backendSelectedChatId; messageId: messageDelegate.messageId; outgoing: messageDelegate.mine; textColor: messageDelegate.mine ? designTheme.messageOutgoingText : designTheme.messageIncomingText; mutedColor: window.secondary; brandBrightColor: designTheme.brandBright; goodColor: designTheme.good; warningColor: designTheme.warning; surfaceColor: designTheme.surface3; borderColor: window.stroke; quoteAccentColor: designTheme.messageQuoteAccent; quoteBackgroundColor: designTheme.messageQuoteBackground; quoteBorderColor: designTheme.messageQuoteBorder; quoteMaxWidth: designTheme.messageQuoteMaxWidth; fontFamily: designTheme.chatFontFamily; iconTone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; catalog: messageCatalog.catalogs[window.currentLocale()]
                                                            onLinkActivated: function(url) { if (!Qt.openUrlExternally(url)) window.serviceNotice = "Não foi possível abrir: " + url }
                                                            onProfileRequested: function(userId, displayName) { window.openMentionProfile(userId, displayName) }
                                                            onAttachmentAction: function(action, name) { window.serviceNotice = (action === "download" ? "Download simulado: " : "Copiado: ") + name }
                                                            onQuoteActivated: function(messageId) { window.navigateToQuotedMessage(messageId) }
                                                        }
                                                    }
                                                    Item {
                                                        id: messageReactionToolbar
                                                        width: reactionButtonsRow.implicitWidth
                                                        height: reactionButtonsRow.implicitHeight
                                                        x: Math.max(0, parent.width - width)
                                                        y: -height - 4
                                                        z: 20
                                                        opacity: messageHover.hovered ? 1 : 0
                                                        enabled: messageHover.hovered
                                                        Behavior on opacity { NumberAnimation { duration: 100 } }
                                                        Rectangle { anchors.fill: parent; anchors.margins: -5; z: -1; radius: 8; color: designTheme.chatMenuBackground; border.color: window.stroke }
                                                        Row {
                                                            id: reactionButtonsRow; anchors.fill: parent; spacing: 1
                                                            Repeater {
                                                                model: ["👍", "❤️", "😂", "😮"]
                                                                delegate: ToolButton {
                                                                    required property string modelData
                                                                    text: modelData; font.pixelSize: 16; implicitWidth: 28; implicitHeight: 28; padding: 0
                                                                    background: Rectangle { radius: 5; color: parent.hovered ? designTheme.surface3 : "transparent"; Behavior on color { ColorAnimation { duration: 100 } } }
                                                                    scale: hovered ? 1.1 : 1
                                                                    Behavior on scale { NumberAnimation { duration: 100 } }
                                                                    ToolTip.text: modelData; ToolTip.visible: hovered
                                                                    onClicked: window.toggleMessageReaction(messageIndex, modelData)
                                                                }
                                                            }
                                                            ToolButton {
                                                                implicitWidth: 28; implicitHeight: 28; padding: 0; display: AbstractButton.IconOnly; palette.buttonText: window.secondary
                                                                contentItem: FluentGlyph { glyph: "\uE84B"; iconFontFamily: fluentIconFont.name; iconPixelSize: 16; iconColor: parent.palette.buttonText }
                                                                background: Rectangle { radius: 5; color: parent.hovered ? designTheme.surface3 : "transparent" }
                                                                ToolTip.text: window.tr("reaction.add", "Adicionar reação"); ToolTip.visible: hovered
                                                                onClicked: { window.messageActionIndex = messageIndex; const point = messageReactionToolbar.mapToItem(Overlay.overlay, 0, 0); messageEmojiPicker.x = Math.max(8, Math.min(window.width - messageEmojiPicker.width - 8, point.x + messageReactionToolbar.width - messageEmojiPicker.width)); messageEmojiPicker.y = Math.max(8, point.y - messageEmojiPicker.height - 6); messageEmojiPicker.open() }
                                                            }
                                                            ToolButton {
                                                                implicitWidth: 28; implicitHeight: 28; padding: 0; display: AbstractButton.IconOnly; palette.buttonText: window.secondary
                                                                contentItem: FluentGlyph { glyph: "\uEC72"; iconFontFamily: fluentIconFont.name; iconPixelSize: 14; iconColor: parent.palette.buttonText }
                                                                background: Rectangle { radius: 5; color: parent.hovered ? designTheme.surface3 : "transparent" }
                                                                ToolTip.text: window.tr("message-actions.more", "Mais ações"); ToolTip.visible: hovered
                                                                onClicked: { window.messageActionIndex = messageIndex; messageActionsPopup.open() }
                                                            }
                                                        }
                                                    }
                                                }
                                                Text { visible: reaction.length > 0; text: reaction; color: window.secondary; font.pixelSize: 11; leftPadding: 7; topPadding: 2; Layout.alignment: mine ? Qt.AlignRight : Qt.AlignLeft }
                                            }
                                            MessageDeliveryStatus {
                                                visible: mine
                                                Layout.alignment: Qt.AlignBottom
                                                Layout.bottomMargin: 2
                                                deliveryState: String(messages.get(messageDelegate.index).deliveryState || "sent")
                                                readReceiptState: String(messages.get(messageDelegate.index).readReceiptState || "")
                                                catalog: messageCatalog.catalogs[window.currentLocale()]
                                                dark: window.dark
                                                highContrast: window.themeChoice === "highContrast"
                                            }
                                            Item { visible: !mine; Layout.fillWidth: true }
                                        }
                                    }
                                }
                                ColumnLayout { anchors.fill: parent; anchors.margins: 16; spacing: 0; visible: window.selectedTab === "shared"
                                    RowLayout { Layout.fillWidth: true; Layout.bottomMargin: 12
                                        Text { text: window.tr("shared-files.label", "Arquivos compartilhados nesta conversa"); color: window.ink; font.pixelSize: 13; font.weight: Font.DemiBold; Layout.fillWidth: true }
                                        ToolButton { icon.source: "assets/fluent/ArrowClockwiseRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 16; icon.height: 16; display: AbstractButton.IconOnly; palette.buttonText: window.secondary; ToolTip.text: window.tr("chat-tabs.refresh", "Atualizar lista local"); ToolTip.visible: hovered; onClicked: conversationIssue = window.tr("demo.localListUpdated", "Lista local atualizada.") }
                                    }
                                    Text { text: window.tr("shared-files.label", "Arquivos compartilhados nesta conversa"); color: window.secondary; font.pixelSize: 10; Layout.bottomMargin: 8 }
                                    Rectangle { visible: conversationIssue.length > 0; Layout.fillWidth: true; Layout.preferredHeight: 32; color: window.raised; radius: 5
                                        Text { anchors.left: parent.left; anchors.leftMargin: 10; anchors.verticalCenter: parent.verticalCenter; text: window.conversationIssue; color: window.secondary; font.pixelSize: 10 }
                                        ToolButton { anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; text: "×"; onClicked: conversationIssue = "" }
                                    }
                                    ListView { Layout.fillWidth: true; Layout.fillHeight: true; clip: true; model: sharedFiles; spacing: 2
                                        delegate: Rectangle { required property string fileName; required property string sender; required property string date; required property string category; width: ListView.view.width; height: 54; radius: 6; color: fileHover.containsMouse ? window.raised : "transparent"
                                            RowLayout { anchors.fill: parent; anchors.leftMargin: 10; anchors.rightMargin: 8; spacing: 10
                                                FluentIcon { name: category === "Imagem" ? "ImageAddRegular" : "DocumentRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 17 }
                                                ColumnLayout { Layout.fillWidth: true; spacing: 2
                                                    Text { text: fileName; color: window.ink; font.pixelSize: 11; elide: Text.ElideRight; Layout.fillWidth: true }
                                                    Text { text: sender + " · " + date + " · " + category; color: window.secondary; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                                                }
                                                ToolButton { icon.source: "assets/fluent/OpenRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: window.secondary; ToolTip.text: window.tr("message-content.openFile", "Abrir arquivo"); ToolTip.visible: hovered; onClicked: conversationIssue = "A abertura de arquivos externos está desativada nesta versão simulada." }
                                            }
                                            MouseArea { id: fileHover; anchors.fill: parent; hoverEnabled: true; acceptedButtons: Qt.NoButton }
                                        }
                                    }
                                }
                                ColumnLayout { anchors.fill: parent; anchors.margins: 16; spacing: 10; visible: window.selectedTab === "apps"
                                    RowLayout { Layout.fillWidth: true
                                    Text { text: window.tr("chat-tabs.section", "Apps e guias da conversa"); color: window.ink; font.pixelSize: 13; font.weight: Font.DemiBold; Layout.fillWidth: true }
                                        ToolButton { icon.source: "assets/fluent/AddRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 16; icon.height: 16; display: AbstractButton.IconOnly; onClicked: window.addChatSiteOpen = !window.addChatSiteOpen; ToolTip.text: window.tr("chat-tabs.addSite", "Adicionar site"); ToolTip.visible: hovered }
                                    }
                                    Text { visible: window.pendingRemoveSite.length > 0; text: window.tr("chat-tabs.confirmUnpinFor", "Confirme a desafixação de {name}").replace("{name}", window.pendingRemoveSite); color: designTheme.warningText; font.pixelSize: 10 }
                                    Text { visible: window.conversationIssue.length > 0 && window.selectedTab === "apps"; text: window.conversationIssue; color: window.secondary; font.pixelSize: 10; wrapMode: Text.Wrap }
                                    Rectangle { visible: window.addChatSiteOpen; Layout.fillWidth: true; Layout.preferredHeight: 90; radius: 7; color: window.raised; border.color: window.stroke
                                        RowLayout { anchors.fill: parent; anchors.margins: 10; spacing: 7
                                            ColumnLayout { Layout.fillWidth: true
                                                TextField { id: siteNameField; Layout.fillWidth: true; placeholderText: window.tr("chat-tabs.tabName", "Nome da guia"); font.pixelSize: 10 }
                                                TextField { id: siteUrlField; Layout.fillWidth: true; placeholderText: "https://example.com"; font.pixelSize: 10 }
                                            }
                                            ColumnLayout {
                                                Button { text: window.tr("chat-tabs.addTab", "Adicionar guia"); enabled: siteNameField.text.trim().length > 0 && (siteUrlField.text.trim().startsWith("https://") || siteUrlField.text.trim().startsWith("http://")); onClicked: { chatWebsiteTabs.append({ appName: siteNameField.text.trim(), siteUrl: siteUrlField.text.trim(), appType: "Website" }); siteNameField.clear(); siteUrlField.clear(); window.addChatSiteOpen = false } }
                                                Button { text: window.tr("chat-members.cancel", "Cancelar"); onClicked: window.addChatSiteOpen = false }
                                            }
                                        }
                                    }
                                    Text { visible: chatWebsiteTabs.count === 0; text: window.tr("chat-tabs.emptyTitle", "Nenhum app ou guia foi encontrado"); color: window.secondary; font.pixelSize: 11; Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 35 }
                                    GridLayout { Layout.fillWidth: true; columns: 2; rowSpacing: 9; columnSpacing: 9
                                        Repeater { model: chatWebsiteTabs
                                            delegate: Rectangle { required property string appName; required property string siteUrl; required property string appType; Layout.fillWidth: true; Layout.preferredHeight: 66; radius: 8; color: window.panel; border.color: window.stroke
                                                RowLayout { anchors.fill: parent; anchors.leftMargin: 12; anchors.rightMargin: 6; spacing: 9
                                                    FluentIcon { name: "WindowHeaderHorizontalRegular"; tone: "brand"; iconSize: 20 }
                                                    ColumnLayout { Layout.fillWidth: true; spacing: 3
                                                        Text { text: appName; color: window.ink; font.pixelSize: 11; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                                                        Text { text: appType; color: window.secondary; font.pixelSize: 9 }
                                                    }
                                                    ToolButton { icon.source: "assets/fluent/OpenRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: window.secondary; ToolTip.text: window.tr("channel-tabs.open", "Abrir site"); ToolTip.visible: hovered; onClicked: conversationIssue = window.tr("channel-tabs.externalDisabled", "A abertura de sites externos está desativada nesta demonstração local.") }
                                                    ToolButton { icon.source: "assets/fluent/" + (window.pendingRemoveSite === appName ? "CheckmarkRegular" : "DeleteRegular") + "-" + (window.pendingRemoveSite === appName ? "brand" : window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: window.secondary; ToolTip.text: window.pendingRemoveSite === appName ? window.tr("chat-tabs.confirmTitle", "Confirmar desafixação") : window.tr("chat-tabs.unpinTitle", "Remover guia da conversa"); ToolTip.visible: hovered; onClicked: { if (window.pendingRemoveSite === appName) { chatWebsiteTabs.remove(index); window.pendingRemoveSite = "" } else window.pendingRemoveSite = appName } }
                                                }
                                            }
                                        }
                                    }
                                    Item { Layout.fillHeight: true }
                                }
                            }
                            Rectangle { visible: conversationIssue.length > 0 && window.selectedTab === "chat"; Layout.fillWidth: true; Layout.preferredHeight: visible ? 29 : 0; Layout.leftMargin: 18; Layout.rightMargin: 18; radius: 4; color: window.raised
                                RowLayout { anchors.fill: parent; anchors.leftMargin: 9; anchors.rightMargin: 4
                                    Text { text: window.conversationIssue; color: window.secondary; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                                    ToolButton { text: "×"; onClicked: window.conversationIssue = "" }
                                }
                            }
                            MessageComposer {
                                id: messageComposer
                                app: window
                                theme: designTheme
                                catalog: messageCatalog.catalogs[window.currentLocale()]
                                onAttachRequested: attachMenu.open()
                                onEmojiRequested: emojiPicker.open()
                                onMoreRequested: attachMenu.open()
                            }
                        }
                    }
                    Loader {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        active: mainPages.currentIndex === 1
                        sourceComponent: Component {
                    Item { // Teams
                        anchors.fill: parent
                        ColumnLayout { anchors.fill: parent; spacing: 0
                            RowLayout { Layout.fillWidth: true; Layout.preferredHeight: 70; Layout.leftMargin: 24; Layout.rightMargin: 24
                                ColumnLayout { Layout.fillWidth: true; spacing: 4
                                Text { text: window.selectedTeamName; color: window.ink; font.pixelSize: 19; font.weight: Font.DemiBold }
                                    Text { text: window.selectedTeamDescription; color: window.secondary; font.pixelSize: 11 }
                                }
                                ToolButton { text: "⋯"; onClicked: teamOptionsMenu.open(); ToolTip.text: window.tr("team-sidebar.teamSettings", "Configurações da equipe"); ToolTip.visible: hovered }
                                Button { text: "＋  " + window.tr("team-sidebar.createTeam", "Criar equipe"); onClicked: teamManagementDialogs.openCreateTeam() }
                            }
                            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: window.stroke }
                            RowLayout { Layout.fillWidth: true; Layout.fillHeight: true; spacing: 0
                                ColumnLayout { Layout.fillWidth: true; Layout.fillHeight: true; Layout.margins: 22; spacing: 15
                                    RowLayout { Layout.fillWidth: true
                                        ColumnLayout { Layout.fillWidth: true; spacing: 3
                                            Text { text: window.selectedTeamChannel; color: window.ink; font.pixelSize: 15; font.weight: Font.DemiBold }
                                            Text { text: window.selectedTeamName + " · " + window.selectedTeamChannelDescription() + (window.selectedTeamIsArchived() ? " · Equipe arquivada" : window.selectedTeamChannelIsArchived() ? " · Canal arquivado" : ""); color: window.secondary; font.pixelSize: 9 }
                                        }
                                        ToolButton { text: "＋"; ToolTip.text: window.tr("channel-conversation.write", "Iniciar uma publicação").replace("{channel}", window.selectedTeamChannel); ToolTip.visible: hovered; onClicked: teamPostComposer.forceActiveFocus() }
                                        ToolButton { text: "⋯"; palette.buttonText: window.secondary; onClicked: teamChannelMenu.open(); ToolTip.text: window.tr("channel-conversation.content", "Opções do canal"); ToolTip.visible: hovered }
                                    }
                                    RowLayout { Layout.fillWidth: true; spacing: 12
                                        Button { text: window.tr("channel-conversation.messages", "Publicações"); highlighted: window.teamChannelView === "messages"; font.pixelSize: 10; onClicked: window.teamChannelView = "messages" }
                                        Button { text: window.tr("channel-conversation.files", "Arquivos"); highlighted: window.teamChannelView === "files"; font.pixelSize: 10; onClicked: window.teamChannelView = "files" }
                                        Button { text: window.tr("channel-conversation.apps", "Guias"); highlighted: window.teamChannelView === "apps"; font.pixelSize: 10; onClicked: window.teamChannelView = "apps" }
                                        Item { Layout.fillWidth: true }
                                        Text { text: window.tr("channel-conversation.messages", "Publicações") + " · " + window.tr("chat-screen.recentMessages", "Mensagens recentes"); color: window.secondary; font.pixelSize: 9 }
                                    }
                                    Rectangle { visible: window.teamChannelView === "messages"; Layout.fillWidth: true; Layout.preferredHeight: 1; color: window.stroke }
                                    TeamChannelConversation {
                                        visible: window.teamChannelView === "messages"
                                        Layout.fillWidth: true
                                        Layout.fillHeight: true
                                        teamName: window.selectedTeamName
                                        channelName: window.selectedTeamChannel
                                        postsModel: teamPosts
                                        theme: designTheme
                                        catalog: messageCatalog.catalogs[window.currentLocale()]
                                        readOnly: window.selectedTeamIsArchived() || window.selectedTeamChannelIsArchived()
                                        authorInitials: "NB"
                                        authorTint: "#52a788"
                                        replyLabeler: function(postId) { return window.teamPostReplyLabel(postId) }
                                        onPublishRequested: function(body) { window.addTeamPost(body) }
                                        onPostMenuRequested: function(postId) { window.activeTeamPostId = postId; teamPostMenu.open() }
                                        onReactionRequested: function(index) { window.toggleTeamPostReaction(index) }
                                        onThreadRequested: function(postId) { window.activeTeamPostId = postId; channelThreadDialog.open() }
                                        onShareRequested: function(postId) { window.serviceNotice = window.tr("message-actions.copyLink", "Copiar link"); serviceInfo.open() }
                                    }
                                    TeamChannelFiles { visible: window.teamChannelView === "files"; Layout.fillWidth: true; Layout.fillHeight: true; teamName: window.selectedTeamName; channelName: window.selectedTeamChannel; catalog: messageCatalog.catalogs[window.currentLocale()]; dark: window.dark; themeVariant: window.themeChoice; ink: window.ink; muted: window.secondary; panel: window.panel; surface: window.raised; line: window.stroke; brand: window.brandBright }
                                    TeamChannelTabs { visible: window.teamChannelView === "apps"; Layout.fillWidth: true; Layout.fillHeight: true; teamName: window.selectedTeamName; channelName: window.selectedTeamChannel; catalog: messageCatalog.catalogs[window.currentLocale()]; ink: window.ink; muted: window.secondary; panel: window.panel; surface: window.raised; line: window.stroke; brand: window.brandBright }
                                }
                            }
                        }
                    }
                        }
                    }
                    Loader {
                        id: calendarPageLoader
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        active: mainPages.currentIndex === 2 || window.pendingCalendarSearchEventId.length > 0
                        sourceComponent: Component {
                    CalendarPage {
                        id: calendarPage
                        theme: designTheme
                        catalog: messageCatalog.catalogs[window.currentLocale()]
                        localeCode: window.currentLocale()
                        eventsModel: events
                        categories: window.calendarCategories
                        dark: window.dark
                        view: window.calendarView
                        monthOffset: window.calendarMonthOffset
                        firstDayOfWeek: window.calendarFirstDay()
                        weekOffset: window.calendarOffset
                        dayOffset: window.calendarDayOffset
                        rangeTitle: function() { return window.calendarRangeTitle() }
                        weekStartDate: function() { return window.calendarWeekStartDate() }
                        dayLongTitle: function() { return window.calendarDayLongTitle() }
                        monthTitle: function() { return window.calendarMonthTitle() }
                        dayLabel: function(index) { return window.calendarDayLabel(index) }
                        dayVisible: function(day, column, eventDate, repeatRule, excludedDates) { return window.calendarEventDayVisible(day, column, eventDate, repeatRule, excludedDates) }
                        eventDateVisible: function(day, date, eventDate, repeatRule, excludedDates, eventEndDate, endHour, allDay) { return window.calendarEventDateVisible(day, date, eventDate, repeatRule, excludedDates, eventEndDate, endHour, allDay) }
                        weekdayHeader: function(index) { return window.calendarWeekdayHeader(index) }
                        monthGridDayCount: function() { return window.calendarMonthGridDayCount() }
                        monthGridDate: function(index) { return window.calendarMonthGridDate(index) }
                        todayDateKey: window.calendarTodayKey
                        accountNow: AppBackend.calendarNow
                        onMoveRequested: function(direction) { window.moveCalendar(direction); Qt.callLater(() => window.refreshCalendar(false)) }
                        onTodayRequested: { window.calendarOffset = 0; window.calendarDayOffset = (window.calendarTodayDate().getUTCDay() - window.calendarFirstDay() + 7) % 7; window.calendarMonthOffset = 0; Qt.callLater(() => window.refreshCalendar(false)) }
                        onRefreshRequested: window.refreshCalendar(true)
                        onViewRequested: function(nextView) { window.calendarView = nextView; Qt.callLater(() => window.refreshCalendar(false)) }
                        onEventRequested: function(eventId, title, occurrenceDate) { calendarPage.openEventDetail(title, occurrenceDate, eventId) }
                        onQuickMeetingRequested: function(title) { window.beginMeeting(title) }
                        onQuickMeetingLinkRequested: function(title) { window.createQuickMeetingLink(title) }
                        onEventJoinRequested: function(joinUrl) { if (joinUrl) Qt.openUrlExternally(joinUrl) }
                        onConversationRequested: function(chatId) {
                            let chatTitle = window.tr("calendar.eventPopover.chat", "Chat da reunião")
                            for (let index = 0; index < conversations.count; index++) {
                                if (conversations.get(index).chatId === chatId) {
                                    chatTitle = conversations.get(index).title
                                    break
                                }
                            }
                            window.changeConversation(chatTitle, chatId)
                            window.page = "Chat"
                        }
                        onActionRequested: function(title, action, eventId, payloadJson) {
                            if (action === "loadAttendees") { AppBackend.load_calendar_attendees(eventId); return }
                            if (["transcripts", "attendanceReports", "attendanceRecords", "transcriptContent"].includes(action)) {
                                let payload = {}
                                try { payload = JSON.parse(payloadJson || "{}") } catch (error) {}
                                AppBackend.load_calendar_activity(action, eventId, payload.recordId || "")
                                return
                            }
                            if (["accept", "tentativelyAccept", "decline", "delete", "personal", "create", "edit", "forward", "duplicate"].includes(action)) {
                                AppBackend.mutate_calendar(action, eventId || "", payloadJson || "{}")
                                return
                            }
                            const labels = {
                                chat: window.tr("calendar.eventPopover.chat", "Abrir conversa da reunião"),
                                transcript: window.tr("calendar.eventPopover.transcripts", "Transcrições"),
                                attendance: window.tr("calendar.eventPopover.attendance", "Relatório de presença"),
                                participants: window.tr("calendar.eventPopover.participants", "Participantes"),
                                copyLink: window.tr("chat-context.copyLink", "Copiar link"),
                                print: "Impressão não disponível.", forward: "Encaminhamento não disponível.", saveIcs: "Exportação ICS não disponível."
                            }
                            window.serviceNotice = labels[action] || action
                            serviceInfo.open()
                        }
                        onAvailabilityRequested: function(addressesJson, startsAt, endsAt) { AppBackend.load_calendar_availability(addressesJson, startsAt, endsAt) }
                        onSaveCalendarFileRequested: function(fileUrl, contents) { AppBackend.save_calendar_file(fileUrl, contents) }
                        onMeetingScheduled: function(title, hour, people, day, date, replaceTitle, startsAt, endsAt, reminder, replaceEventId, transactionId, allDay) {
                            const attendees = (people || "").split(/[;,\n]/).map(value => value.trim()).filter(Boolean)
                                .map(address => ({ emailAddress: { address: address }, type: "required" }))
                            const payload = {
                                subject: title,
                                start: { dateTime: startsAt, timeZone: "UTC" },
                                end: { dateTime: endsAt, timeZone: "UTC" },
                                isAllDay: allDay === true,
                                attendees: attendees,
                                isOnlineMeeting: true,
                                onlineMeetingProvider: "teamsForBusiness",
                                transactionId: transactionId,
                                isReminderOn: reminder >= 0,
                                reminderMinutesBeforeStart: Math.max(0, reminder)
                            }
                            let eventId = ""
                            if (replaceTitle) {
                                delete payload.attendees
                                delete payload.isOnlineMeeting
                                delete payload.onlineMeetingProvider
                                delete payload.transactionId
                                eventId = replaceEventId || ""
                            }
                            AppBackend.mutate_calendar(replaceTitle ? "edit" : "create", eventId, JSON.stringify(payload))
                        }
                        onDayRequested: function(dayDate) {
                            const base = window.calendarWeekStartDate()
                            const elapsed = Math.floor((dayDate.getTime() - base.getTime()) / 86400000)
                            window.calendarOffset = Math.floor(elapsed / 7)
                            window.calendarDayOffset = ((elapsed % 7) + 7) % 7
                            if (window.calendarView === "Mês") {
                                const today = window.calendarTodayDate()
                                window.calendarMonthOffset = (dayDate.getUTCFullYear() - today.getUTCFullYear()) * 12 + dayDate.getUTCMonth() - today.getUTCMonth()
                            }
                            Qt.callLater(() => window.refreshCalendar(false))
                        }
                    }
                        }
                        onLoaded: {
                            window.loadedCalendarPage = item
                            item.applyCalendarActivity(AppBackend.calendarActivityJson)
                            item.applyCalendarAttendees(AppBackend.calendarAttendeesJson)
                            item.setQuickMeetingLink(window.quickMeetingLink, window.quickMeetingIssue)
                            if (window.pendingCalendarSearchEventId.length) {
                                for (let index = 0; index < events.count; ++index) {
                                    const candidate = events.get(index)
                                    if (candidate.eventId !== window.pendingCalendarSearchEventId) continue
                                    window.pendingCalendarSearchEventId = ""
                                    Qt.callLater(() => window.loadedCalendarPage.openEventDetail(candidate.title, candidate.eventDate, candidate.eventId))
                                    break
                                }
                            }
                        }
                        onActiveChanged: if (!active) window.loadedCalendarPage = null
                    }
                    Loader {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        active: mainPages.currentIndex === 3
                        sourceComponent: Component {
                    GlobalSearchPage {
                        app: window
                        theme: designTheme
                        messageResults: globalSearchMessages
                        peopleModel: directoryPeople
                        conversationsModel: conversations
                        teamsModel: teams
                        channelsModel: teamChannels
                        filesModel: sharedFiles
                        eventsModel: calendarSearchResults
                        translate: function(key, fallback, values) { return window.tr(key, fallback, values) }
                        resultCount: function() { return window.globalSearchResultCount() }
                        messageMatches: function(author, body, date, chatTitle) { return window.globalSearchMessageMatches(author, body, date, chatTitle) }
                        textMatches: function(value) { return window.globalSearchTextMatches(value) }
                        teamHasMatchingChannel: function(teamName) { return window.teamHasMatchingChannel(teamName) }
                        onOpenMessageRequested: function(chatTitle, messageIndex) { window.openGlobalSearchMessage(chatTitle, messageIndex) }
                        onOpenPersonRequested: function(displayName) { window.selectedDirectoryPerson = displayName; directoryPersonDialog.open() }
                        onOpenConversationRequested: function(title) { window.changeConversation(title); window.page = "Chat" }
                        onOpenChannelRequested: function(teamName, channelName) { window.selectedTeamName = teamName; window.selectedTeamChannel = channelName; window.page = "Equipes" }
                        onOpenMeetingRequested: function(title, eventId, startsAt) { window.navigateToCalendarSearchResult(eventId, startsAt) }
                    }
                        }
                    }
                    Loader {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        active: mainPages.currentIndex === 4
                        sourceComponent: Component {
                    SettingsPage {
                        theme: designTheme
                        catalog: messageCatalog.catalogs[window.currentLocale()]
                        localeCode: window.localeChoiceCode()
                        dark: window.dark
                        themeChoice: window.themeChoice
                        showChatPreviews: window.showChatPreviews
                        mockActionDescription: messageCatalog.mockedActionNotice[window.currentLocale()]
                        feedback: window.settingsFeedback
                        onLocaleSelected: function(code) { window.localeChoice = code; uiSettings.localeChoice = code }
                        onThemeSelected: function(choice) { window.themeChoice = choice }
                        onChatPreviewsSelected: function(enabled) { window.showChatPreviews = enabled; uiSettings.showChatPreviews = enabled }
                        onVerifySessionRequested: window.settingsFeedback = messageCatalog.mockedActionNotice[window.currentLocale()]
                        onConnectAccountRequested: { authWindow.visible = true; authWindow.raise(); authWindow.requestActivate() }
                    }
                        }
                    }
                }
        Behavior on opacity { NumberAnimation { duration: 170 } }
            }
        }
    }

    Popup { id: appMenu; y: 38; x: window.width - 220; width: 200; padding: 6; background: Rectangle { color: window.panel; radius: 7; border.color: window.stroke }
        Column { width: parent.width
            MenuItem { text: window.tr("app-rail.settings", "Configurações"); onTriggered: window.page = "Configurações" }
            MenuItem { text: window.tr("demo.aboutTitle", "Sobre"); onTriggered: aboutDialog.open() }
        }
    }
    Popup { id: serviceInfo; x: 76; y: 134; width: 280; padding: 14; background: Rectangle { color: window.panel; radius: 8; border.color: window.stroke }
        ColumnLayout { anchors.fill: parent; spacing: 8
            Text { text: window.serviceNotice; color: window.ink; font.pixelSize: 13; font.weight: Font.DemiBold }
            Text { text: messageCatalog.mockedActionNotice[window.currentLocale()]; color: window.secondary; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Button { text: window.tr("message-dialog.close", "Fechar"); Layout.alignment: Qt.AlignRight; onClicked: serviceInfo.close() }
        }
    }
    Popup { id: navMenu; y: 90; x: 295; width: 190; padding: 6; background: Rectangle { color: window.panel; radius: 7; border.color: window.stroke }
        Column { width: parent.width
            MenuItem { text: window.tr("chat-list.newMessage", "Nova mensagem"); onTriggered: newItemDialog.open() }
            MenuItem { text: window.tr("team-sidebar.createTeam", "Criar equipe"); onTriggered: teamManagementDialogs.openCreateTeam() }
            MenuItem { text: window.tr("calendar-screen.calendar", "Calendário"); onTriggered: window.page = "Calendário" }
        }
    }
    ChatContextMenu {
        id: chatContextMenu
        catalog: messageCatalog.catalogs[window.currentLocale()]
        theme: designTheme
        chatTitle: window.contextChatTitle
        anchorX: window.contextMenuX
        anchorY: window.contextMenuY
        unread: { const i = window.chatIndex(window.contextChatTitle); return i >= 0 && conversations.get(i).unread.length > 0 }
        muted: { const i = window.chatIndex(window.contextChatTitle); return i >= 0 && conversations.get(i).muted }
        sections: chatSections
        onOpenWindowRequested: window.openDetachedChatWindow(window.contextChatTitle)
        onMarkReadRequested: window.setContextChatUnread(false)
        onMarkUnreadRequested: window.setContextChatUnread(true)
        onMuteRequested: window.toggleContextChatMute()
        onMoveToSectionRequested: window.moveContextChatToSection(sectionId)
        onCreateSectionRequested: window.createChatSection(title)
        onManageAppsRequested: { window.changeConversation(window.contextChatTitle); window.selectedTab = "apps"; window.page = "Chat" }
        onWorkflowsRequested: { window.serviceNotice = window.tr("chat-context.workflows", "Definir fluxos de trabalho"); serviceInfo.open() }
        onCopyLinkRequested: { window.conversationIssue = window.tr("chat-context.copyLink", "Copiar link") }
        onRemoveHistoryRequested: window.removeContextChatHistory()
        onHideRequested: window.hideContextChat()
    }
    Popup { id: chatMenu; y: 94; x: window.width - 250; width: 210; padding: 6; background: Rectangle { color: window.panel; radius: 7; border.color: window.stroke }
        Column { width: parent.width
            MenuItem { text: window.tr("chat-context.openWindow", "Abrir em uma nova janela"); onTriggered: window.openDetachedChatWindow(window.selectedChat) }
            MenuItem { text: window.tr("chat-list.participants", "Participantes"); onTriggered: chatMembersDialog.open() }
            MenuItem { text: window.tr("chat-list.searchConversation", "Buscar nesta conversa"); onTriggered: { searchDrawer.open(); conversationSearchField.forceActiveFocus() } }
            MenuItem { text: window.tr("chat-list.apps", "Aplicativos"); onTriggered: window.selectedTab = "apps" }
            MenuItem { text: window.tr("meeting.openCalendar", "Abrir calendário"); onTriggered: window.page = "Calendário" }
            MenuItem { text: callsSidebar.visible ? window.tr("chat-screen-labels.collapseCallPanel", "Fechar painel de chamadas") : window.tr("chat-screen-labels.expandCallPanel", "Abrir painel de chamadas"); onTriggered: callsSidebar.visible ? callsSidebar.close() : window.openCallsPane() }
            MenuItem { text: window.tr("message-dialog.pinnedTitle", "Mensagens fixadas"); enabled: pinnedMessages.count > 0; onTriggered: pinnedMessagesPopup.open() }
        }
    }
    Popup { id: pinnedActions; x: window.width - 230; y: 151; width: 205; padding: 5; background: Rectangle { color: window.panel; radius: 7; border.color: window.stroke }
        Column { width: parent.width
            MenuItem { text: window.tr("message-dialog.openPinnedMessage", "Ir para a mensagem fixada"); onTriggered: window.openPinnedMessage(window.pinnedMessageIndex) }
            MenuItem { text: window.tr("message-dialog.pinnedTitle", "Mensagens fixadas"); onTriggered: pinnedMessagesPopup.open() }
            MenuItem { text: window.tr("message-actions.unpin", "Desafixar para todos"); onTriggered: window.togglePinnedMessage(window.pinnedMessageIndex) }
        }
    }
    Popup { id: pinnedMessagesPopup; x: window.width - 430; y: 170; width: 400; height: 300; modal: true; padding: 12; background: Rectangle { color: window.panel; radius: 9; border.color: window.stroke }
        ColumnLayout { anchors.fill: parent; spacing: 8
            RowLayout { Layout.fillWidth: true
                Text { text: window.tr("message-dialog.pinnedTitle", "Mensagens fixadas"); color: window.ink; font.pixelSize: 14; font.weight: Font.DemiBold; Layout.fillWidth: true }
                ToolButton { text: "×"; onClicked: pinnedMessagesPopup.close() }
            }
            Text { text: window.tr("message-dialog.pinnedActions", "Ações de mensagens fixadas") + " · " + window.selectedChat; color: window.secondary; font.pixelSize: 10 }
            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: window.stroke }
            ListView { Layout.fillWidth: true; Layout.preferredHeight: 200; clip: true; spacing: 5; model: pinnedMessages
                delegate: Rectangle { required property int messageIndex; width: ListView.view.width; height: 58; radius: 6; color: window.raised
                    RowLayout { anchors.fill: parent; anchors.leftMargin: 9; anchors.rightMargin: 5; spacing: 7
                        ColumnLayout { Layout.fillWidth: true; spacing: 3
                            Text { text: messageIndex >= 0 && messageIndex < messages.count ? messages.get(messageIndex).author : window.tr("message-dialog.messageUnavailable", "Mensagem não disponível neste momento."); color: window.ink; font.pixelSize: 9; font.weight: Font.DemiBold }
                            Text { text: messageIndex >= 0 && messageIndex < messages.count ? messages.get(messageIndex).body : window.tr("chat-screen.pinnedNotFound", "A mensagem fixada não está disponível."); color: window.secondary; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                        }
                        ToolButton { text: "↗"; ToolTip.text: window.tr("message-dialog.openPinnedMessage", "Ir para a mensagem fixada"); ToolTip.visible: hovered; onClicked: { pinnedMessagesPopup.close(); window.openPinnedMessage(messageIndex) } }
                        ToolButton { text: "×"; ToolTip.text: window.tr("team-sidebar.unpin", "Desafixar"); ToolTip.visible: hovered; onClicked: window.togglePinnedMessage(messageIndex) }
                    }
                }
            }
            Text { visible: pinnedMessages.count === 0; text: window.tr("message-dialog.noPins", "Esta conversa não tem mensagens fixadas."); color: window.secondary; font.pixelSize: 11; Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 24 }
            Item { Layout.fillHeight: true }
        }
    }
    Dialog { id: savedMessagesDialog; title: window.tr("message-dialog.savedTitle", "Mensagens salvas"); modal: true; standardButtons: Dialog.Close; anchors.centerIn: parent
        ColumnLayout { width: 490; spacing: 9
            Text { text: window.tr("demo.savedMessagesDescription", "Mensagens de exemplo salvas localmente nesta demonstração."); color: window.secondary; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true }
            ListView { Layout.fillWidth: true; Layout.preferredHeight: Math.min(contentHeight, 350); clip: true; spacing: 4; model: savedMessages
                delegate: Rectangle { required property int index; required property string author; required property string chatTitle; required property string time; required property string body; width: ListView.view.width; height: 78; radius: 7; color: window.panel; border.color: window.stroke
                    ColumnLayout { anchors.fill: parent; anchors.margins: 9; spacing: 3
                        RowLayout { Layout.fillWidth: true
                            Text { text: window.localizeBackendText(author) + " · " + window.localizeBackendText(chatTitle); color: window.ink; font.pixelSize: 9; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                            Text { text: time; color: window.secondary; font.pixelSize: 8 }
                        }
                        Text { text: body; color: window.secondary; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                        RowLayout { Layout.fillWidth: true
                            Item { Layout.fillWidth: true }
                            Button { text: window.tr("calls.openConversation", "Abrir conversa"); flat: true; font.pixelSize: 8; onClicked: { savedMessagesDialog.close(); window.openSavedMessage(index) } }
                            Button { text: window.tr("message-dialog.removeSaved", "Remover dos salvos"); flat: true; font.pixelSize: 8; onClicked: savedMessages.remove(index) }
                        }
                    }
                }
            }
            Text { visible: savedMessages.count === 0; text: window.tr("message-dialog.noneSaved", "Nenhuma mensagem salva"); color: window.secondary; font.pixelSize: 11; Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 24 }
        }
    }
    Dialog { id: mentionsDialog; title: window.tr("message-dialog.mentionsTitle", "Menções"); modal: true; standardButtons: Dialog.Close; anchors.centerIn: parent
        onClosed: window.pendingMentionChatTitle = ""
        ColumnLayout { width: 490; spacing: 9
            RowLayout { Layout.fillWidth: true
                Text { text: mentionItems.count + " " + window.tr("message-dialog.mentionsTitle", "Menções"); color: window.secondary; font.pixelSize: 10; Layout.fillWidth: true }
                Button { text: window.tr("message-dialog.markAllRead", "Marcar todas como lidas"); flat: true; font.pixelSize: 9; onClicked: { for (let i = 0; i < mentionItems.count; ++i) mentionItems.setProperty(i, "read", true) } }
            }
            Text { visible: mentionItems.count === 0; text: window.tr("message-dialog.noMentions", "Nenhuma menção encontrada"); color: window.secondary; font.pixelSize: 11; Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 24 }
            Text { text: window.tr("demo.mentionsDescription", "Menções de exemplo disponíveis nesta demonstração local."); color: window.secondary; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
            ListView { Layout.fillWidth: true; Layout.preferredHeight: Math.min(contentHeight, 330); clip: true; spacing: 5; model: mentionItems
                delegate: Rectangle { required property int index; required property string author; required property string chatTitle; required property string kind; required property string time; required property string body; required property bool read; width: ListView.view.width; height: 92; radius: 7; color: read ? window.panel : window.raised; border.color: window.stroke
                    ColumnLayout { anchors.fill: parent; anchors.margins: 9; spacing: 4
                        RowLayout { Layout.fillWidth: true; spacing: 8
                            Text { text: window.localizeBackendText(author); color: window.ink; font.pixelSize: 9; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.maximumWidth: 180 }
                            Rectangle { radius: height / 2; height: 18; implicitWidth: mentionKindLabel.implicitWidth + 12; color: window.raised; border.color: window.stroke
                                Text { id: mentionKindLabel; anchors.centerIn: parent; text: kind === "channel" ? window.tr("message-dialog.channelMention", "Menção no canal") : kind === "team" ? window.tr("message-dialog.teamMention", "Menção na equipe") : window.tr("message-dialog.personalMention", "Menção pessoal"); color: window.secondary; font.pixelSize: 8; font.weight: Font.Medium }
                            }
                            Rectangle { width: 7; height: 7; radius: 4; color: read ? "transparent" : window.brandBright }
                            Item { Layout.fillWidth: true }
                            Text { text: time; color: window.secondary; font.pixelSize: 8 }
                        }
                        Text { text: window.localizeBackendText(chatTitle); color: window.secondary; font.pixelSize: 8; elide: Text.ElideRight; Layout.fillWidth: true }
                        Text { text: body; color: window.secondary; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                        RowLayout { Layout.fillWidth: true
                            Item { Layout.fillWidth: true }
                            Button { visible: !read; text: window.tr("chat-context.markRead", "Marcar como lida"); flat: true; font.pixelSize: 8; onClicked: mentionItems.setProperty(index, "read", true) }
                            Button { text: window.tr("calls.openConversation", "Abrir conversa"); flat: true; font.pixelSize: 8; onClicked: window.openMentionConversation(chatTitle) }
                        }
                    }
                }
            }
        }
    }
    Popup { id: messageActionsPopup; x: window.width - 258; y: window.height - 340; width: 220; padding: 5; background: Rectangle { color: window.panel; radius: 7; border.color: window.stroke }
        Column { width: parent.width
            MenuItem { text: window.tr("message-actions.reply", "Responder com citação"); onTriggered: { if (window.messageActionIndex >= 0) { composer.text = "“" + messages.get(window.messageActionIndex).body + "”\n"; composer.forceActiveFocus() } } }
            MenuItem { text: window.tr("message-actions.forward", "Encaminhar"); onTriggered: { window.forwardMessageIndex = window.messageActionIndex; messageActionsPopup.close(); forwardMessageDialog.open() } }
            MenuItem { text: window.tr("message-actions.copyLink", "Copiar link"); onTriggered: conversationIssue = "Link local da mensagem copiado para demonstração." }
            MenuItem { text: window.isMessagePinned(window.messageActionIndex) ? window.tr("message-actions.unpin", "Desafixar") : window.tr("message-actions.pin", "Fixar"); onTriggered: window.togglePinnedMessage(window.messageActionIndex) }
            MenuItem { text: window.isMessageSaved(window.messageActionIndex) ? window.tr("message-actions.unsave", "Remover das salvas") : window.tr("message-actions.save", "Salvar mensagem"); onTriggered: { window.saveMessageLocally(window.messageActionIndex); messageActionsPopup.close() } }
            MenuItem { text: window.tr("message-actions.markUnread", "Marcar como não lida"); onTriggered: { window.markConversationUnread(); messageActionsPopup.close() } }
            MenuItem { text: window.messageActionIndex >= 0 && window.messageActionIndex < messages.count && messages.get(window.messageActionIndex).important ? window.tr("message-actions.unimportant", "Remover importância") : window.tr("message-actions.important", "Marcar como importante"); onTriggered: { if (window.messageActionIndex >= 0 && window.messageActionIndex < messages.count) messages.setProperty(window.messageActionIndex, "important", !messages.get(window.messageActionIndex).important); messageActionsPopup.close() } }
            MenuItem { text: window.tr("message-actions.edit", "Editar mensagem"); enabled: window.messageActionIndex >= 0 && window.messageActionIndex < messages.count && messages.get(window.messageActionIndex).mine; onTriggered: { editMessageIndex = window.messageActionIndex; editMessageField.text = messages.get(window.messageActionIndex).body; editMessageDialog.open() } }
            MenuItem { text: window.tr("message-actions.delete", "Excluir mensagem"); enabled: window.messageActionIndex >= 0 && window.messageActionIndex < messages.count && messages.get(window.messageActionIndex).mine; onTriggered: { deleteMessageIndex = window.messageActionIndex; deleteMessageDialog.open() } }
        }
    }
    Dialog { id: forwardMessageDialog; title: window.tr("message-actions.forwardTitle", "Encaminhar mensagem"); modal: true; standardButtons: Dialog.Ok | Dialog.Cancel; anchors.centerIn: parent
        ColumnLayout { width: 350; spacing: 10
            Text { text: window.forwardMessageIndex >= 0 && window.forwardMessageIndex < messages.count ? messages.get(window.forwardMessageIndex).body : "Mensagem indisponível"; color: window.ink; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true; Layout.maximumHeight: 90 }
            Text { text: window.tr("message-dialog.openConversation", "Enviar para uma conversa"); color: window.secondary; font.pixelSize: 10 }
            ComboBox { id: forwardTarget; Layout.fillWidth: true; model: conversations; textRole: "title"; currentIndex: conversations.count > 1 ? 1 : 0 }
        }
        onAccepted: { if (forwardMessageIndex >= 0 && forwardMessageIndex < messages.count && conversations.count > 0) window.forwardMessageTo(conversations.get(forwardTarget.currentIndex).title); forwardMessageIndex = -1 }
        onRejected: forwardMessageIndex = -1
    }
    FileDialog {
        id: imageAttachmentDialog
        title: "Selecionar imagem para enviar"
        fileMode: FileDialog.OpenFile
        nameFilters: ["Imagens (*.png *.jpg *.jpeg *.gif *.webp)"]
        onAccepted: {
            const fileUrl = selectedFile.toString()
            let fileName = fileUrl.split(/[?#]/)[0].split("/").pop() || "imagem"
            try { fileName = decodeURIComponent(fileName) } catch (error) { }
            window.pendingAttachmentPath = fileUrl
            window.pendingAttachmentName = fileName
            window.pendingAttachmentKind = "image"
            window.formattingOpen = true
        }
    }
    FileDialog {
        id: fileAttachmentDialog
        title: "Selecionar arquivo para enviar"
        fileMode: FileDialog.OpenFile
        onAccepted: {
            const fileUrl = selectedFile.toString()
            let fileName = fileUrl.split(/[?#]/)[0].split("/").pop() || "arquivo"
            try { fileName = decodeURIComponent(fileName) } catch (error) { }
            window.pendingAttachmentPath = fileUrl
            window.pendingAttachmentName = fileName
            window.pendingAttachmentKind = "file"
            window.formattingOpen = true
        }
    }
    Popup { id: attachMenu; x: Math.max(8, window.width - width - 16); y: Math.max(8, window.height - height - 64); width: 210; padding: 6; background: Rectangle { color: window.panel; radius: 7; border.color: window.stroke }
        Column { width: parent.width
            MenuItem { visible: AppBackend.authState !== 2; text: "Anexar arquivo de demonstração"; onTriggered: { window.pendingAttachmentPath = ""; window.pendingAttachmentName = "planejamento-sprint-42.pdf"; window.formattingOpen = true } }
            MenuItem { text: "Selecionar arquivo"; onTriggered: { attachMenu.close(); fileAttachmentDialog.open() } }
            MenuItem { text: "Selecionar imagem"; onTriggered: { attachMenu.close(); imageAttachmentDialog.open() } }
            MenuItem { visible: AppBackend.authState !== 2; text: "Anexar imagem de demonstração"; onTriggered: { window.pendingAttachmentPath = ""; window.pendingAttachmentName = "captura-de-tela.png"; window.formattingOpen = true } }
            MenuItem { text: window.tr("message-composer.addCode", "Adicionar código"); onTriggered: { composer.insert(composer.cursorPosition, "\n```\n// bloco de código\n```\n"); composer.forceActiveFocus(); attachMenu.close() } }
            MenuItem { text: window.importantDraft ? "Remover importância" : "Marcar como importante"; onTriggered: window.importantDraft = !window.importantDraft }
            MenuItem { text: "Compartilhar localização"; onTriggered: { composer.insert(composer.cursorPosition, " Localização compartilhada"); conversationIssue = "Localização simulada inserida na mensagem." } }
            MenuItem {
                text: window.tr("schedule-meeting.schedule", "Agendar reunião")
                onTriggered: {
                    window.page = "Calendário"
                    Qt.callLater(function() {
                        if (window.loadedCalendarPage) window.loadedCalendarPage.openScheduleDialog()
                    })
                }
            }
        }
    }
    Popup { id: emojiPicker; x: Math.max(8, window.width - width - 42); y: Math.max(8, window.height - height - 64); width: 250; height: 110; padding: 8; background: Rectangle { color: window.panel; radius: 8; border.color: window.stroke }
        GridLayout { anchors.fill: parent; columns: 4; rowSpacing: 3; columnSpacing: 3
            Repeater { model: ["😀", "😂", "😍", "👍", "❤️", "🎉", "🙏", "🤔"]
                delegate: ToolButton { required property string modelData; text: modelData; font.pixelSize: 20; onClicked: { composer.insert(composer.cursorPosition, modelData); composer.forceActiveFocus(); emojiPicker.close() } }
            }
        }
    }
    Popup { id: messageEmojiPicker; width: 210; height: 102; padding: 8; background: Rectangle { color: window.panel; radius: 8; border.color: window.stroke }
        GridLayout { anchors.fill: parent; columns: 4; rowSpacing: 3; columnSpacing: 3
            Repeater { model: ["😀", "😂", "😍", "👍", "❤️", "🎉", "🙏", "🤔"]
                delegate: ToolButton { required property string modelData; text: modelData; font.pixelSize: 20; onClicked: { window.toggleMessageReaction(window.messageActionIndex, modelData); messageEmojiPicker.close() } }
            }
        }
    }
    Popup { id: helpPopup; y: 38; x: window.width - 300; width: 230; padding: 12; background: Rectangle { color: window.panel; radius: 7; border.color: window.stroke }
        Text { text: "Superior Teams\n\nInterface local de demonstração. Integrações e dados estão simulados."; color: window.ink; font.pixelSize: 11; wrapMode: Text.Wrap; width: 205 }
    }
    Dialog { id: newItemDialog; title: window.page === "Equipes" ? window.tr("team-sidebar.createTeam", "Criar uma equipe") : window.tr("chat-list.newMessage", "Nova mensagem"); modal: true; standardButtons: Dialog.Ok | Dialog.Cancel; anchors.centerIn: parent
        ColumnLayout { width: 340
            Text { text: window.page === "Equipes" ? window.tr("team-sidebar.teamName", "Nome da equipe") : window.tr("chat-list.groupName", "Nome do grupo"); color: window.ink }
            TextField { id: newName; Layout.fillWidth: true; placeholderText: window.page === "Equipes" ? window.tr("team-sidebar.teamName", "Nome da equipe") : window.tr("chat-list.groupName", "Nome do grupo") }
        }
        onAccepted: {
            if (newName.text.trim() && window.page === "Chat") {
                conversations.insert(0, { title: newName.text, preview: "Novo chat", initials: newName.text.slice(0,2).toUpperCase(), tint: "#7772b4", time: "agora", unread: "", group: true, muted: false, section: "conversations" })
                window.changeConversation(newName.text)
            } else if (newName.text.trim() && window.page === "Equipes") {
                teams.append({ name: newName.text, tint: "#7772b4" })
            }
            newName.clear()
        }
    }
    Dialog { id: renameChatDialog; title: window.tr("chat-list.renameGroup", "Renomear grupo"); modal: true; standardButtons: Dialog.Save | Dialog.Cancel; anchors.centerIn: parent
        ColumnLayout { width: 340
            Text { text: window.tr("chat-list.groupName", "Nome do grupo"); color: window.ink }
            TextField { id: renameChatName; Layout.fillWidth: true; selectByMouse: true }
        }
        onAccepted: {
            const nextName = renameChatName.text.trim()
            const idx = window.chatIndex(window.selectedChat)
            if (nextName.length && idx >= 0) {
                conversations.setProperty(idx, "title", nextName)
                window.selectedChat = nextName
                window.refreshChatMembers(nextName)
                window.conversationIssue = "Nome do grupo atualizado localmente."
            }
        }
    }
    Menu { id: teamOptionsMenu
        MenuItem { text: window.tr("team-members.teamMembers", "Membros da equipe"); onTriggered: teamMembersDialog.open() }
        MenuItem { text: window.tr("team-sidebar.manageTags", "Gerenciar tags"); onTriggered: { activeTeamTagId = ""; teamTagsDialog.open() } }
        MenuItem { text: window.tr("team-settings.title", "Configurações da equipe"); onTriggered: teamSettingsDialog.open() }
        MenuItem { text: window.tr("team-sidebar.rename", "Renomear equipe"); onTriggered: teamManagementDialogs.openEditTeam() }
        MenuItem { text: window.tr("team-sidebar.newChannel", "Criar canal"); enabled: window.selectedTeamCan("allowCreateUpdateChannels"); onTriggered: teamManagementDialogs.openCreateChannel() }
        MenuItem { text: { const i = window.teamIndex(selectedTeamName); return i >= 0 && teams.get(i).archived ? window.tr("team-sidebar.restoreTeam", "Restaurar equipe") : window.tr("team-sidebar.archiveTeam", "Arquivar equipe") } onTriggered: { const i = window.teamIndex(selectedTeamName); if (i >= 0) teams.setProperty(i, "archived", !teams.get(i).archived); conversationIssue = window.tr("demo.localListUpdated", "Estado da equipe atualizado localmente.") } }
    }
    Menu { id: teamChannelMenu
        MenuItem { text: { const i = window.teamChannelIndex(selectedTeamName, selectedTeamChannel); return i >= 0 && teamChannels.get(i).pinned ? window.tr("team-sidebar.unpin", "Desafixar") : window.tr("team-sidebar.pin", "Fixar") } onTriggered: window.toggleTeamChannelPin() }
        MenuItem { text: window.tr("team-sidebar.rename", "Renomear canal"); enabled: window.selectedTeamCan("allowCreateUpdateChannels"); onTriggered: teamManagementDialogs.openRenameChannel() }
        MenuItem { text: window.tr("team-members.channelMembers", "Membros do canal"); onTriggered: channelMembersDialog.open() }
        MenuItem { text: { const i = window.teamChannelIndex(selectedTeamName, selectedTeamChannel); return i >= 0 && teamChannels.get(i).archived ? window.tr("team-sidebar.restore", "Restaurar") : window.tr("team-sidebar.archive", "Arquivar") } onTriggered: teamManagementDialogs.openArchiveChannel() }
        MenuItem { text: window.tr("team-sidebar.delete", "Excluir"); enabled: window.selectedTeamCan("allowDeleteChannels"); onTriggered: teamManagementDialogs.openDeleteChannel() }
    }
    Menu { id: teamPostMenu
        MenuItem { text: window.tr("channel-conversation.edit", "Editar publicação"); enabled: { const i = window.activeTeamPostIndex(); return i >= 0 && teamPosts.get(i).author === "Neverson Bento" && window.selectedTeamCan("allowUserEditMessages") } onTriggered: { const i = window.activeTeamPostIndex(); if (i >= 0) { editTeamPostText.text = teamPosts.get(i).body; editTeamPostDialog.open() } } }
        MenuItem { text: window.tr("message-actions.important", "Marcar como importante"); onTriggered: window.toggleActiveTeamPostImportant() }
        MenuItem { text: window.tr("chat-context.copyLink", "Copiar link"); onTriggered: window.conversationIssue = "Link da publicação copiado para a demonstração local." }
        MenuItem { text: window.tr("channel-conversation.delete", "Excluir publicação"); enabled: { const i = window.activeTeamPostIndex(); return i >= 0 && teamPosts.get(i).author === "Neverson Bento" && window.selectedTeamCan("allowUserDeleteMessages") } onTriggered: deleteTeamPostDialog.open() }
    }
    TeamManagementDialogs {
        id: teamManagementDialogs
        app: window
        theme: designTheme
        catalog: messageCatalog.catalogs[window.currentLocale()]
        teamName: window.selectedTeamName
        teamDescription: window.selectedTeamDescription
        channelName: window.selectedTeamChannel
        channelArchived: window.selectedTeamChannelIsArchived()
        onCreateTeamRequested: function(name, description, channel) {
            if (window.teamIndex(name) >= 0) { conversationIssue = "Já existe uma equipe com esse nome."; return }
            teams.append({ name: name, description: description, tint: "#7772b4", archived: false, allowCreateUpdateChannels: true, allowCreatePrivateChannels: true, allowDeleteChannels: true, allowUserEditMessages: true, allowUserDeleteMessages: true })
            teamChannels.append({ teamName: name, name: channel, description: "Canal inicial da equipe", membershipType: "standard", archived: false, pinned: false })
            teamMemberItems.append({ teamName: name, displayName: "Neverson Bento", role: "Proprietário", initials: "NB", tint: "#52a788" })
            selectedTeamName = name; selectedTeamDescription = description; selectedTeamChannel = channel; page = "Equipes"
        }
        onCreateChannelRequested: function(name, description, membershipType) {
            if (!window.selectedTeamCan("allowCreateUpdateChannels")) { conversationIssue = "A equipe não permite criar canais."; return }
            if (window.teamChannelIndex(selectedTeamName, name) >= 0) { conversationIssue = "Já existe um canal com esse nome nesta equipe."; return }
            teamChannels.append({ teamName: selectedTeamName, name: name, description: description || "Canal da equipe", membershipType: membershipType, archived: false, pinned: false })
            selectedTeamChannel = name
        }
        onUpdateTeamRequested: function(nextName, nextDescription) {
            const i = window.teamIndex(selectedTeamName)
            if (i < 0) return
            const oldName = selectedTeamName
            if (nextName !== oldName && window.teamIndex(nextName) >= 0) { conversationIssue = "Já existe uma equipe com esse nome."; return }
            teams.setProperty(i, "name", nextName); teams.setProperty(i, "description", nextDescription)
            for (let j = 0; j < teamChannels.count; ++j) if (teamChannels.get(j).teamName === oldName) teamChannels.setProperty(j, "teamName", nextName)
            for (let j = 0; j < teamPosts.count; ++j) if (teamPosts.get(j).teamName === oldName) teamPosts.setProperty(j, "teamName", nextName)
            for (let j = 0; j < teamMemberItems.count; ++j) if (teamMemberItems.get(j).teamName === oldName) teamMemberItems.setProperty(j, "teamName", nextName)
            selectedTeamName = nextName; selectedTeamDescription = nextDescription
        }
        onRenameChannelRequested: function(nextName, nextDescription) {
            const i = window.teamChannelIndex(selectedTeamName, selectedTeamChannel)
            if (i < 0 || (nextName !== selectedTeamChannel && window.teamChannelIndex(selectedTeamName, nextName) >= 0)) { conversationIssue = "Já existe um canal com esse nome nesta equipe."; return }
            const oldName = selectedTeamChannel
            teamChannels.setProperty(i, "name", nextName); teamChannels.setProperty(i, "description", nextDescription)
            for (let j = 0; j < teamPosts.count; ++j) if (teamPosts.get(j).teamName === selectedTeamName && teamPosts.get(j).channelName === oldName) teamPosts.setProperty(j, "channelName", nextName)
            selectedTeamChannel = nextName
        }
        onArchiveChannelRequested: window.archiveSelectedTeamChannel()
        onDeleteChannelRequested: window.deleteSelectedTeamChannel()
    }
    TeamMembersDialog {
        id: teamMembersDialog
        app: window
        theme: designTheme
        catalog: messageCatalog.catalogs[window.currentLocale()]
        members: teamMemberItems
        directoryPeople: directoryPeople
        teamName: window.selectedTeamName
        memberCount: window.teamMemberCount()
        archived: window.selectedTeamIsArchived()
        onAddRequested: function(person) { window.addTeamMemberLocally(person) }
        onInviteRequested: function(email) {
            const displayName = email.split("@")[0]
            teamMemberItems.append({ teamName: window.selectedTeamName, displayName: displayName, role: "Guest", initials: displayName.slice(0, 2).toUpperCase(), tint: "#7772b4" })
            conversationIssue = "Convite de convidado simulado para " + email + "."
        }
    }
    TeamMembersDialog {
        id: channelMembersDialog
        app: window
        theme: designTheme
        catalog: messageCatalog.catalogs[window.currentLocale()]
        members: window.selectedTeamChannelMembershipType() === "standard" ? teamMemberItems : channelMemberItems
        directoryPeople: directoryPeople
        teamName: window.selectedTeamName
        memberCount: window.teamMemberCount()
        archived: window.selectedTeamIsArchived() || window.selectedTeamChannelIsArchived()
        mode: "channel"
        channelName: window.selectedTeamChannel
        membershipType: window.selectedTeamChannelMembershipType()
    }
    TeamSettingsDialog {
        id: teamSettingsDialog
        app: window
        theme: designTheme
        catalog: messageCatalog.catalogs[window.currentLocale()]
        teams: teams
        teamName: window.selectedTeamName
        archived: window.selectedTeamIsArchived()
    }
    TeamTagsDialog {
        id: teamTagsDialog
        app: window
        theme: designTheme
        catalog: messageCatalog.catalogs[window.currentLocale()]
        tags: teamTags
        tagMembers: teamTagMembers
        teamMembers: teamMemberItems
        teamName: window.selectedTeamName
        archived: window.selectedTeamIsArchived()
    }
    Dialog { id: editTeamPostDialog; title: "Editar publicação"; modal: true; standardButtons: Dialog.Save | Dialog.Cancel; anchors.centerIn: parent
        TextArea { id: editTeamPostText; width: 380; height: 130; wrapMode: TextEdit.Wrap; placeholderText: "Escreva sua publicação"; color: window.ink; background: Rectangle { color: window.canvas; border.color: window.stroke; radius: 5 } }
        onAccepted: { const i = window.activeTeamPostIndex(); if (i >= 0 && editTeamPostText.text.trim().length) { teamPosts.setProperty(i, "body", editTeamPostText.text.trim()); conversationIssue = "Publicação atualizada localmente." } }
    }
    Dialog { id: deleteTeamPostDialog; title: "Excluir publicação?"; modal: true; standardButtons: Dialog.Yes | Dialog.Cancel; anchors.centerIn: parent
        Text { text: "A publicação e suas respostas serão removidas desta demonstração local."; color: window.ink; wrapMode: Text.Wrap; width: 330 }
        onAccepted: window.deleteActiveTeamPost()
    }
    Dialog { id: channelThreadDialog; title: "Respostas da publicação"; modal: true; standardButtons: Dialog.Close; anchors.centerIn: parent
        ColumnLayout { width: 480; height: 390; spacing: 9
            Text { text: { const i = window.activeTeamPostIndex(); return i >= 0 ? teamPosts.get(i).author + " · " + teamPosts.get(i).time : "Publicação indisponível" } color: window.ink; font.pixelSize: 10; font.weight: Font.DemiBold }
            Text { text: { const i = window.activeTeamPostIndex(); return i >= 0 ? teamPosts.get(i).body : "" } color: window.secondary; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: window.stroke }
            ListView { Layout.fillWidth: true; Layout.fillHeight: true; clip: true; spacing: 9; model: teamPostReplies
                delegate: ColumnLayout { required property string postId; required property string author; required property string initials; required property string time; required property string body; required property string reaction
                    property bool forPost: postId === window.activeTeamPostId; visible: forPost; height: forPost ? implicitHeight : 0; width: ListView.view.width; spacing: 3
                    RowLayout { Layout.fillWidth: true
                        Text { text: window.localizeBackendText(author); color: window.ink; font.pixelSize: 9; font.weight: Font.DemiBold; Layout.fillWidth: true }
                        Text { text: time; color: window.secondary; font.pixelSize: 8 }
                        Button { text: reaction.length ? reaction : "♡"; font.pixelSize: 8; onClicked: { const item = teamPostReplies.get(index); teamPostReplies.setProperty(index, "reaction", item.reaction.length ? "" : "👍 1") } }
                    }
                    Text { text: body; color: window.ink; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true }
                    Rectangle { Layout.fillWidth: true; height: 1; color: window.stroke }
                }
            }
            RowLayout { Layout.fillWidth: true; spacing: 7
                TextField { id: teamReplyText; Layout.fillWidth: true; placeholderText: window.tr("channel-conversation.replyPlaceholder", "Responder nesta conversa"); onAccepted: { window.sendTeamPostReply(text); clear() } }
                Button { text: "Enviar"; enabled: teamReplyText.text.trim().length > 0; onClicked: { window.sendTeamPostReply(teamReplyText.text); teamReplyText.clear() } }
            }
        }
    }
    ChatMembersDialog {
        id: chatMembersDialog
        theme: designTheme
        catalog: messageCatalog.catalogs[window.currentLocale()]
        members: chatMembers
        conversationTitle: window.selectedChat
        groupConversation: window.isGroupConversation()
        localeCode: window.currentLocale()
    }
    Dialog { id: aboutDialog; title: window.tr("demo.aboutTitle", "Sobre"); modal: true; standardButtons: Dialog.Ok; anchors.centerIn: parent
        Text { text: "Superior Teams\n" + window.tr("demo.localDataNotice", "Interface local de demonstração. Dados e integrações estão simulados."); color: window.ink; font.pixelSize: 12; wrapMode: Text.Wrap; width: 300 }
    }
    Popup { id: searchDrawer; x: window.width - 380; y: 45; width: 370; height: window.height - 45; modal: false; background: Rectangle { color: window.panel; border.color: window.stroke }
        ColumnLayout { anchors.fill: parent; anchors.margins: 14; spacing: 9
            RowLayout { Layout.fillWidth: true
                Text { text: window.tr("search.conversation.aria", "Pesquisar nesta conversa"); color: window.ink; font.pixelSize: 14; font.bold: true; Layout.fillWidth: true }
                ToolButton { text: "×"; onClicked: searchDrawer.close() }
            }
            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 36; radius: 5; color: window.canvas; border.color: conversationSearchField.activeFocus ? window.brandBright : window.stroke
                RowLayout { anchors.fill: parent; anchors.leftMargin: 8; anchors.rightMargin: 6; spacing: 7
                    FluentIcon { name: "SearchRegular"; tone: window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light"; iconSize: 15 }
                    TextField { id: conversationSearchField; Layout.fillWidth: true; placeholderText: window.tr("search.conversation.placeholder", "Insira uma palavra-chave de pesquisa…"); color: window.ink; placeholderTextColor: window.secondary; font.pixelSize: 11; background: null; onTextChanged: { window.conversationSearchTerm = text; window.selectedTab = "chat" } }
                    ToolButton { visible: conversationSearchField.text.length > 0; text: "×"; onClicked: conversationSearchField.clear() }
                }
            }
            RowLayout { Layout.fillWidth: true; spacing: 5
                Button { text: window.tr("search.conversation.attachments", "Arquivos"); font.pixelSize: 9; highlighted: window.conversationSearchAttachments; onClicked: window.conversationSearchAttachments = !window.conversationSearchAttachments }
                Button { text: window.tr("chat-list.mentions", "Menções"); font.pixelSize: 9; highlighted: window.conversationSearchMentions; onClicked: window.conversationSearchMentions = !window.conversationSearchMentions }
                ToolButton { icon.source: "assets/fluent/CalendarMonthRegular-" + (window.themeChoice === "highContrast" ? "brand" : window.dark ? "muted" : "light") + ".svg"; icon.width: 15; icon.height: 15; display: AbstractButton.IconOnly; palette.buttonText: window.conversationSearchAfter.length || window.conversationSearchBefore.length ? window.brandBright : window.secondary; ToolTip.text: window.tr("search.conversation.date", "Data"); ToolTip.visible: hovered; onClicked: searchDatePopup.open() }
                TextField { Layout.fillWidth: true; placeholderText: window.tr("search.global.sender", "Remetente"); text: window.conversationSearchSender; onTextChanged: window.conversationSearchSender = text; font.pixelSize: 9; color: window.ink; background: Rectangle { radius: 12; color: window.raised; border.color: window.stroke } }
            }
            Text { visible: conversationSearchField.text.length < 2; text: window.tr("search.conversation.prompt", "Digite pelo menos 2 caracteres para pesquisar mensagens neste chat."); color: window.secondary; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Text { visible: conversationSearchField.text.length >= 2; text: window.tr("demo.localSearchResults", "Resultados de exemplo para “{term}” na demonstração local.", { term: conversationSearchField.text }); color: window.secondary; font.pixelSize: 10 }
            Text { visible: conversationSearchField.text.length >= 2 && countMessageSearchMatches() === 0; text: window.tr("search.conversation.noResults", "Nenhuma mensagem encontrada para “{term}”.", { term: conversationSearchField.text }); color: window.secondary; font.pixelSize: 10; Layout.topMargin: 10 }
            ListView { id: conversationSearchResults; visible: conversationSearchField.text.length >= 2; Layout.fillWidth: true; Layout.fillHeight: true; clip: true; spacing: 3; model: messages
                delegate: Rectangle { required property int index; required property string author; required property string time; required property string date; required property string body; required property bool hasAttachment; width: ListView.view.width; height: messageMatchesSearch(author, body, date, hasAttachment) ? 64 : 0; visible: height > 0; radius: 5; color: resultHover.containsMouse ? window.raised : "transparent"
                    ColumnLayout { anchors.fill: parent; anchors.leftMargin: 8; anchors.rightMargin: 8; spacing: 2
                        RowLayout { Layout.fillWidth: true
                            Text { text: window.localizeBackendText(author); color: window.ink; font.pixelSize: 10; font.weight: Font.DemiBold; Layout.fillWidth: true }
                            Text { text: time; color: window.secondary; font.pixelSize: 9 }
                        }
                        Text { text: body; color: window.secondary; font.pixelSize: 10; elide: Text.ElideRight; maximumLineCount: 2; wrapMode: Text.Wrap; Layout.fillWidth: true }
                    }
                    MouseArea { id: resultHover; anchors.fill: parent; hoverEnabled: true; onClicked: { searchDrawer.close(); window.selectedTab = "chat"; Qt.callLater(function() { messageList.positionViewAtIndex(index, ListView.Center) }) } }
                }
            }
            Item { Layout.fillHeight: true; visible: conversationSearchField.text.length < 2 }
        }
        enter: Transition { NumberAnimation { property: "x"; from: window.width; to: window.width - 380; duration: 180; easing.type: Easing.OutCubic } }
    }
    Popup {
        id: searchFlyout
        x: Math.max(8, (window.width - width) / 2)
        y: appTopBar.y + (appTopBar.height - 32) / 2 + 32
        width: Math.min(620, window.width - 24)
        height: Math.min(410, window.height - 72)
        padding: 0
        modal: false
        focus: false
        closePolicy: Popup.CloseOnEscape
        background: Rectangle {
            color: designTheme.searchInputBackground
            topLeftRadius: 0; topRightRadius: 0; bottomLeftRadius: 8; bottomRightRadius: 8
            border.color: designTheme.divider
        }

        ColumnLayout {
            anchors.fill: parent
            spacing: 0
            RowLayout {
                Layout.fillWidth: true; Layout.leftMargin: 12; Layout.rightMargin: 12
                Layout.topMargin: 8; Layout.bottomMargin: 8; spacing: 6
                Repeater {
                    model: [
                        { key: "messages", label: window.tr("search.categories.messages", "Mensagens") },
                        { key: "files", label: window.tr("search.categories.files", "Arquivos") },
                        { key: "channels", label: window.tr("search.categories.channels", "Canais") },
                        { key: "groups", label: window.tr("search.categories.groups", "Chats em grupo") },
                        { key: "meetings", label: window.tr("search.categories.meetings", "Reuniões") },
                        { key: "images", label: window.tr("search.categories.images", "Imagens") }
                    ]
                    delegate: Button {
                        required property var modelData
                        implicitHeight: 28; leftPadding: 10; rightPadding: 10
                        hoverEnabled: true
                        text: modelData.label; font.pixelSize: 12; font.weight: Font.Medium
                        onClicked: window.flyoutSearchCategory = modelData.key
                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                        contentItem: Text { text: parent.text; color: window.flyoutSearchCategory === modelData.key ? designTheme.textOnAccent : window.ink; font: parent.font; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                        background: Rectangle {
                            radius: 16
                            color: window.flyoutSearchCategory === modelData.key ? "#2F2F4A" : parent.hovered ? designTheme.surface3 : designTheme.surface2
                        }
                    }
                }
            }
            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: designTheme.line }

            ScrollView {
                id: searchFlyoutScroll
                Layout.fillWidth: true; Layout.fillHeight: true; clip: true
                contentWidth: availableWidth
                ColumnLayout {
                    width: searchFlyoutScroll.availableWidth
                    spacing: 0
                    ColumnLayout {
                        visible: window.searchText.trim().length === 0
                        Layout.fillWidth: true; Layout.leftMargin: 10; Layout.rightMargin: 10; Layout.topMargin: 10
                        spacing: 5
                        Text { Layout.leftMargin: 8; text: window.tr("search.flyout.people", "Pessoas"); color: window.secondary; font.pixelSize: 12 }
                        GridLayout {
                            Layout.fillWidth: true; columns: 7; rowSpacing: 4; columnSpacing: 4
                            Repeater {
                                model: directoryPeople
                                delegate: Button {
                                    required property string displayName
                                    required property string initials
                                    required property string tint
                                    Layout.fillWidth: true; Layout.preferredHeight: 72; padding: 2
                                    hoverEnabled: true
                                    onClicked: { window.searchText = displayName; window.flyoutSearchCategory = "people"; searchFlyout.close() }
                                    HoverHandler { cursorShape: Qt.PointingHandCursor }
                                    contentItem: ColumnLayout {
                                        spacing: 3
                                        Rectangle {
                                            Layout.alignment: Qt.AlignHCenter
                                            Layout.preferredWidth: 36; Layout.preferredHeight: 36; radius: 18; color: tint
                                            border.color: Qt.rgba(1, 1, 1, 0.12)
                                            Text { anchors.centerIn: parent; text: initials; color: "white"; font.pixelSize: 11; font.weight: Font.DemiBold }
                                        }
                                        Text {
                                            Layout.fillWidth: true; text: displayName; color: window.ink; font.pixelSize: 10
                                            horizontalAlignment: Text.AlignHCenter; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight
                                        }
                                    }
                                    background: Rectangle { radius: 6; color: parent.hovered ? designTheme.surface2 : "transparent" }
                                }
                            }
                        }
                        RowLayout {
                            Layout.fillWidth: true; Layout.topMargin: 7; Layout.leftMargin: 8
                            Text { text: window.tr("search.flyout.recent", "Pesquisas recentes"); color: window.secondary; font.pixelSize: 12; Layout.fillWidth: true }
                        }
                        Text {
                            Layout.fillWidth: true; Layout.leftMargin: 2; Layout.topMargin: 6
                            text: window.tr("search.flyout.recentEmpty", "Suas pesquisas recentes aparecerão aqui.")
                            color: window.secondary; font.pixelSize: 12; wrapMode: Text.Wrap
                        }
                        ColumnLayout {
                            Layout.fillWidth: true; Layout.topMargin: 8; spacing: 1
                            Repeater {
                                model: searchRecentConversations
                                delegate: Button {
                                    required property string title
                                    required property string preview
                                    required property string date
                                    Layout.fillWidth: true; implicitHeight: 40; leftPadding: 10; rightPadding: 10
                                    hoverEnabled: true
                                    onClicked: { window.changeConversation(title); window.page = "Chat"; searchFlyout.close() }
                                    HoverHandler { cursorShape: Qt.PointingHandCursor }
                                    contentItem: RowLayout {
                                        spacing: 9
                                        Rectangle {
                                            Layout.preferredWidth: 28; Layout.preferredHeight: 28; radius: 14
                                            color: Qt.rgba(designTheme.brandBright.r, designTheme.brandBright.g, designTheme.brandBright.b, 0.2)
                                            FluentIcon { anchors.centerIn: parent; name: "PeopleRegular"; tone: "brand"; iconSize: 15 }
                                        }
                                        ColumnLayout {
                                            Layout.fillWidth: true; spacing: 2
                                            Text { Layout.fillWidth: true; text: title; color: window.ink; font.pixelSize: 14; elide: Text.ElideRight }
                                            Text { Layout.fillWidth: true; text: preview; color: window.secondary; font.pixelSize: 12; elide: Text.ElideRight }
                                        }
                                        Text { text: date; color: window.secondary; font.pixelSize: 11 }
                                    }
                                    background: Rectangle { radius: 6; color: parent.hovered ? designTheme.surface2 : "transparent" }
                                }
                            }
                        }
                    }
                    ListView {
                        visible: window.searchText.trim().length > 0
                        Layout.fillWidth: true; Layout.preferredHeight: visible ? contentHeight : 0
                        clip: true; spacing: 2; model: globalSearchMessages
                        delegate: Rectangle {
                            required property string chatTitle
                            required property string author
                            required property string body
                            required property string date
                            required property string time
                            required property int messageIndex
                            property bool match: window.globalSearchTextMatches(body + " " + author + " " + chatTitle)
                            visible: match && window.flyoutSearchCategory === "messages"
                            height: visible ? 57 : 0; width: ListView.view.width; radius: 6
                            color: flyoutItem.containsMouse ? designTheme.surface2 : "transparent"
                            RowLayout {
                                anchors.fill: parent; anchors.leftMargin: 12; anchors.rightMargin: 12; spacing: 10
                                Rectangle {
                                    Layout.preferredWidth: 32; Layout.preferredHeight: 32; radius: 16; color: designTheme.surface3
                                    FluentIcon { anchors.centerIn: parent; name: "ChatRegular"; tone: "muted"; iconSize: 16 }
                                }
                                ColumnLayout { Layout.fillWidth: true; spacing: 2
                                    Text { text: window.localizeBackendText(author) + " · " + window.localizeBackendText(chatTitle); color: window.ink; font.pixelSize: 12; font.weight: Font.Medium; elide: Text.ElideRight; Layout.fillWidth: true }
                                    Text { text: body; color: window.secondary; font.pixelSize: 11; elide: Text.ElideRight; Layout.fillWidth: true }
                                }
                                Text { text: date + " " + time; color: window.secondary; font.pixelSize: 10 }
                            }
                            MouseArea { id: flyoutItem; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: { searchFlyout.close(); window.changeConversation(chatTitle); window.page = "Chat"; Qt.callLater(function() { messageList.positionViewAtIndex(messageIndex, ListView.Center) }) } }
                        }
                    }
                }
            }
            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: designTheme.lineSoft }
            RowLayout {
                Layout.fillWidth: true; Layout.leftMargin: 12; Layout.rightMargin: 12; Layout.topMargin: 5; Layout.bottomMargin: 5
                Text { text: window.tr("search.flyout.feedback", "Enviar comentários"); color: window.secondary; font.pixelSize: 11; Layout.fillWidth: true; horizontalAlignment: Text.AlignRight }
                FluentIcon { name: "ThumbLikeRegular"; tone: "muted"; iconSize: 15 }
                FluentIcon { name: "ThumbDislikeRegular"; tone: "muted"; iconSize: 15 }
            }
            Button {
                Layout.alignment: Qt.AlignRight; Layout.rightMargin: 10; Layout.bottomMargin: 8
                visible: window.searchText.trim().length > 0
                hoverEnabled: true
                text: window.tr("search.flyout.showAll", "Exibir todos os resultados") + "  ›"
                HoverHandler { cursorShape: Qt.PointingHandCursor }
                onClicked: { globalSearchCategory = flyoutSearchCategory; page = "Buscar"; searchFlyout.close() }
            }
        }
    }
    Popup { id: searchDatePopup; x: window.width - 255; y: 145; width: 238; padding: 12; background: Rectangle { color: window.panel; radius: 8; border.color: window.stroke }
        ColumnLayout { anchors.fill: parent; spacing: 8
            Text { text: window.tr("search.conversation.date", "Data"); color: window.ink; font.pixelSize: 11; font.weight: Font.DemiBold }
            TextField { Layout.fillWidth: true; placeholderText: window.tr("search.conversation.from", "De") + " · AAAA-MM-DD"; inputMask: "9999-99-99"; text: window.conversationSearchAfter; onTextChanged: window.conversationSearchAfter = text; font.pixelSize: 10 }
            TextField { Layout.fillWidth: true; placeholderText: window.tr("search.conversation.to", "Até") + " · AAAA-MM-DD"; inputMask: "9999-99-99"; text: window.conversationSearchBefore; onTextChanged: window.conversationSearchBefore = text; font.pixelSize: 10 }
            Button { Layout.alignment: Qt.AlignRight; text: window.tr("search.flyout.clear", "Limpar"); onClicked: { window.conversationSearchAfter = ""; window.conversationSearchBefore = "" } }
        }
    }
    Dialog { id: editMessageDialog; title: window.tr("message-dialog.editMessage", "Editar mensagem"); modal: true; standardButtons: Dialog.Save | Dialog.Cancel; anchors.centerIn: parent
        ColumnLayout { width: 390; spacing: 8
            Text { text: window.tr("demo.editMessageDescription", "Edite o conteúdo desta mensagem nesta demonstração local."); color: window.secondary; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true }
            TextArea { id: editMessageField; Layout.fillWidth: true; Layout.preferredHeight: 110; wrapMode: TextEdit.Wrap; color: window.ink; background: Rectangle { color: window.canvas; border.color: window.stroke; radius: 5 } }
        }
        onAccepted: { if (window.editMessageIndex >= 0 && window.editMessageIndex < messages.count && editMessageField.text.trim().length) messages.setProperty(window.editMessageIndex, "body", editMessageField.text.trim()); window.editMessageIndex = -1 }
        onRejected: window.editMessageIndex = -1
    }
    Dialog { id: deleteMessageDialog; title: window.tr("message-dialog.deleteMessage", "Excluir mensagem?"); modal: true; standardButtons: Dialog.Yes | Dialog.No; anchors.centerIn: parent
        ColumnLayout { width: 330; spacing: 8
            Text { text: window.tr("demo.deleteMessageDescription", "A mensagem será removida apenas desta demonstração local."); color: window.secondary; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }
        }
        onAccepted: {
            if (window.deleteMessageIndex >= 0 && window.deleteMessageIndex < messages.count) {
                const removedIndex = window.deleteMessageIndex
                messages.remove(removedIndex)
                for (let i = pinnedMessages.count - 1; i >= 0; --i) {
                    const pin = pinnedMessages.get(i).messageIndex
                    if (pin === removedIndex) pinnedMessages.remove(i)
                    else if (pin > removedIndex) pinnedMessages.setProperty(i, "messageIndex", pin - 1)
                }
                window.syncPinnedPrimary()
            }
            window.deleteMessageIndex = -1
        }
        onRejected: window.deleteMessageIndex = -1
    }
    Popup { id: profilePopup; x: window.width - 320; y: 45; width: 290; height: 340; modal: false; background: Rectangle { color: window.panel; radius: 8; border.color: window.stroke }
        ColumnLayout { anchors.fill: parent; anchors.margins: 20; spacing: 10
            Rectangle { Layout.alignment: Qt.AlignHCenter; width: 66; height: 66; radius: 33; color: "#52a788"; Text { anchors.centerIn: parent; text: "NB"; color: "white"; font.pixelSize: 19; font.bold: true } }
            Text { Layout.alignment: Qt.AlignHCenter; text: "Neverson Bento"; color: window.ink; font.pixelSize: 15; font.bold: true }
            Text { Layout.alignment: Qt.AlignHCenter; text: window.tr("presence.status.online", "Disponível"); color: designTheme.good; font.pixelSize: 11 }
            Rectangle { Layout.fillWidth: true; height: 1; color: window.stroke }
            Text { text: "neverson@example.test"; color: window.secondary; font.pixelSize: 10 }
            Item { Layout.fillHeight: true }
            Button { Layout.fillWidth: true; text: window.tr("chat-sections.close", "Fechar"); onClicked: profilePopup.close() }
            Button { Layout.fillWidth: true; text: "Sair da conta"; onClicked: { profilePopup.close(); authWindow.visible = true; authWindow.raise(); authWindow.requestActivate() } }
        }
    }
    Dialog { id: directoryPersonDialog; title: "Perfil"; modal: true; standardButtons: Dialog.Close; anchors.centerIn: parent
        ColumnLayout { width: 340; spacing: 9
            Rectangle { Layout.alignment: Qt.AlignHCenter; width: 68; height: 68; radius: 34; color: window.directoryPersonTint(window.selectedDirectoryPerson); Text { anchors.centerIn: parent; text: window.directoryPersonInitials(window.selectedDirectoryPerson); color: "white"; font.pixelSize: 18; font.bold: true } }
            Text { Layout.alignment: Qt.AlignHCenter; text: window.selectedDirectoryPerson; color: window.ink; font.pixelSize: 15; font.weight: Font.DemiBold }
            Text { Layout.alignment: Qt.AlignHCenter; text: window.directoryPersonRole(window.selectedDirectoryPerson); color: window.secondary; font.pixelSize: 11 }
            Rectangle { Layout.fillWidth: true; Layout.topMargin: 4; Layout.bottomMargin: 4; height: 1; color: window.stroke }
            Text { text: "Disponível · superior.example"; color: window.secondary; font.pixelSize: 10 }
            RowLayout { Layout.fillWidth: true; spacing: 8
                Button { Layout.fillWidth: true; text: window.tr("message-dialog.message", "Mensagem"); highlighted: true; onClicked: { directoryPersonDialog.close(); window.changeConversation(window.selectedDirectoryPerson); window.page = "Chat" } }
                Button { Layout.fillWidth: true; text: window.tr("chat-sections.close", "Fechar"); onClicked: directoryPersonDialog.close() }
            }
        }
    }
    Connections { target: window; function onShowProfileChanged() { if (window.showProfile) profilePopup.open(); else profilePopup.close() } }
    function snapshotCurrentMessages() {
        let snapshot = []
        for (let i = 0; i < messages.count; ++i) {
            const m = messages.get(i)
            snapshot.push({ author: m.author, initials: m.initials, tint: m.tint, time: m.time, date: m.date, body: m.body, contentJson: m.contentJson || "", mine: m.mine, reaction: m.reaction, hasAttachment: m.hasAttachment, important: m.important })
        }
        return snapshot
    }
    function saveMessageLocally(index) {
        if (index < 0 || index >= messages.count) return
        const message = messages.get(index)
        for (let i = 0; i < savedMessages.count; ++i) {
            const saved = savedMessages.get(i)
            if (saved.chatTitle === selectedChat && saved.author === message.author && saved.body === message.body) {
                savedMessages.remove(i)
                conversationIssue = "Mensagem removida das salvas nesta sessão local."
                return
            }
        }
        savedMessages.insert(0, { author: message.author, chatTitle: selectedChat, time: message.time, body: message.body })
        conversationIssue = "Mensagem salva nesta sessão local."
    }
    function isMessageSaved(index) {
        if (index < 0 || index >= messages.count) return false
        const message = messages.get(index)
        for (let i = 0; i < savedMessages.count; ++i) { const saved = savedMessages.get(i); if (saved.chatTitle === selectedChat && saved.author === message.author && saved.body === message.body) return true }
        return false
    }
    function markConversationUnread() {
        for (let i = 0; i < conversations.count; ++i) if (conversations.get(i).title === selectedChat) { conversations.setProperty(i, "unread", "1"); break }
        conversationIssue = "Conversa marcada como não lida nesta demonstração local."
    }
    function chatIndex(title) {
        for (let i = 0; i < conversations.count; ++i) if (conversations.get(i).title === title) return i
        return -1
    }
    function messagesForDetachedChat(title, chat) {
        if (title === selectedChat) return snapshotCurrentMessages()
        if (Object.prototype.hasOwnProperty.call(messageHistory, title)) return messageHistory[title].slice()
        if (clearedChatHistory[title]) return []
        return ChatListMockData.initialMessagesFor(title, chat.initials, chat.tint)
    }
    function sharedFilesSnapshot() {
        const result = []
        for (let i = 0; i < sharedFiles.count; ++i) {
            const file = sharedFiles.get(i)
            result.push({ fileName: file.fileName, sender: file.sender, date: file.date, category: file.category })
        }
        return result
    }
    function appTabsSnapshot() {
        const result = []
        for (let i = 0; i < chatWebsiteTabs.count; ++i) {
            const item = chatWebsiteTabs.get(i)
            result.push({ appName: item.appName, appType: item.appType })
        }
        return result
    }
    function openDetachedChatWindow(title) {
        if (AppBackend.authState === 2) {
            serviceNotice = "A janela de conversa destacada ainda não está ligada à sessão autenticada."
            serviceInfo.open()
            return
        }
        const conversationIndex = chatIndex(title)
        if (conversationIndex < 0) return
        const chat = conversations.get(conversationIndex)
        const existing = detachedChatWindows[chat.chatId]
        if (existing) {
            existing.visible = true
            existing.raise()
            existing.requestActivate()
            return
        }
        const detached = detachedChatWindowComponent.createObject(window, {
            chatId: chat.chatId,
            chatTitle: chat.title,
            initials: chat.initials,
            tint: chat.tint,
            group: chat.group,
            initialMessages: messagesForDetachedChat(title, chat),
            initialSharedFiles: sharedFilesSnapshot(),
            initialApps: appTabsSnapshot()
        })
        if (!detached) {
            serviceNotice = window.tr("chat-screen.chatWindowFailed", "Não foi possível abrir outra janela de conversa.")
            serviceInfo.open()
            return
        }
        const next = Object.assign({}, detachedChatWindows)
        next[chat.chatId] = detached
        detachedChatWindows = next
        detached.visible = true
        detached.raise()
        detached.requestActivate()
    }
    function forgetDetachedChatWindow(chatId) {
        if (!detachedChatWindows[chatId]) return
        const next = Object.assign({}, detachedChatWindows)
        delete next[chatId]
        detachedChatWindows = next
    }
    function acceptDetachedChatMessages(title, snapshot, message) {
        const history = Object.assign({}, messageHistory)
        history[title] = snapshot
        messageHistory = history
        const chatIdx = chatIndex(title)
        if (message && chatIdx >= 0) {
            conversations.setProperty(chatIdx, "preview", window.tr("chat-preview.you", "Você") + ": " + message.body)
            conversations.setProperty(chatIdx, "time", "agora")
        }
        if (title === selectedChat) {
            messages.clear()
            for (let i = 0; i < snapshot.length; ++i) messages.append(snapshot[i])
            scrollMessageListToLatest()
        }
    }
    function mirrorMessageToDetachedWindow(title, message) {
        const conversationIndex = chatIndex(title)
        if (conversationIndex < 0) return
        const detached = detachedChatWindows[conversations.get(conversationIndex).chatId]
        if (detached) detached.appendMessage(message, false)
    }
    function openChatContext(title, localX, localY) {
        const point = chatList.mapToItem(window.contentItem, localX, localY)
        contextChatTitle = title
        contextMenuX = point.x
        contextMenuY = point.y
        chatContextMenu.open()
    }
    function setContextChatUnread(unread) {
        const i = chatIndex(contextChatTitle)
        if (i >= 0) conversations.setProperty(i, "unread", unread ? "1" : "")
        conversationIssue = unread ? window.tr("chat-context.markUnread", "Marcar como não lida") : window.tr("chat-context.markRead", "Marcar como lida")
    }
    function toggleContextChatMute() {
        const i = chatIndex(contextChatTitle)
        if (i >= 0) conversations.setProperty(i, "muted", !conversations.get(i).muted)
    }
    function chatSectionIndex(sectionId) {
        for (let i = 0; i < chatSections.count; ++i) if (chatSections.get(i).sectionId === sectionId) return i
        return -1
    }
    function chatSectionTitle(sectionId) {
        const i = chatSectionIndex(sectionId)
        if (i < 0) return window.tr("chat-sections.conversations", "Conversas")
        const section = chatSections.get(i)
        if (section.kind === "favorites") return window.tr("chat-sections.favorites", "Favoritos")
        if (section.kind === "conversations") return window.tr("chat-sections.conversations", "Conversas")
        return section.title
    }
    function moveContextChatToSection(sectionId) {
        const i = chatIndex(contextChatTitle)
        const sectionIndex = chatSectionIndex(sectionId)
        if (i < 0 || sectionIndex < 0) return
        const section = chatSections.get(sectionIndex)
        AppBackend.change_chat_sections(JSON.stringify({
            kind: "moveChat",
            chatId: conversations.get(i).chatId,
            sectionId: section.kind === "conversations" ? null : sectionId
        }))
    }
    function createChatSection(title) {
        const clean = title.trim()
        if (!clean) return
        AppBackend.change_chat_sections(JSON.stringify({ kind: "create", name: clean }))
    }
    function removeContextChatHistory() {
        messageHistory[contextChatTitle] = []
        clearedChatHistory[contextChatTitle] = true
        pinnedMessageHistory[contextChatTitle] = []
        const i = chatIndex(contextChatTitle)
        if (i >= 0) conversations.setProperty(i, "preview", "")
        if (selectedChat === contextChatTitle) {
            messages.clear()
            pinnedMessages.clear()
            syncPinnedPrimary()
        }
        conversationIssue = window.tr("chat-context.removeHistory", "Remover histórico de chats")
    }
    function hideContextChat() {
        const i = chatIndex(contextChatTitle)
        if (i < 0) return
        const hiddenTitle = contextChatTitle
        conversations.remove(i)
        if (selectedChat === hiddenTitle) {
            if (conversations.count) changeConversation(conversations.get(Math.min(i, conversations.count - 1)).title)
            else { selectedChat = ""; messages.clear(); pinnedMessages.clear(); syncPinnedPrimary() }
        }
        conversationIssue = window.tr("chat-context.hide", "Ocultar")
    }
    function forwardMessageTo(targetTitle) {
        if (forwardMessageIndex < 0 || forwardMessageIndex >= messages.count || !targetTitle) return
        const source = messages.get(forwardMessageIndex)
        const forwarded = { author: "Neverson Bento", initials: "NB", tint: "#52a788", time: Qt.formatTime(new Date(), "hh:mm"), date: Qt.formatDate(new Date(), "yyyy-MM-dd"), body: "Encaminhada de " + selectedChat + ":\n" + source.body, contentJson: source.contentJson || "", mine: true, reaction: "", hasAttachment: source.hasAttachment, important: false }
        clearedChatHistory[targetTitle] = false
        if (targetTitle === selectedChat) {
            messages.append(forwarded)
            messageHistory[targetTitle] = snapshotCurrentMessages()
        } else {
            let history = messageHistory[targetTitle] ? messageHistory[targetTitle].slice() : []
            history.push(forwarded)
            messageHistory[targetTitle] = history
        }
        for (let i = 0; i < conversations.count; ++i) if (conversations.get(i).title === targetTitle) { conversations.setProperty(i, "preview", window.tr("chat-preview.you", "Você") + ": " + forwarded.body); conversations.setProperty(i, "time", "agora"); break }
        conversationIssue = "Mensagem encaminhada nesta demonstração local."
    }
    function isMessagePinned(index) {
        for (let i = 0; i < pinnedMessages.count; ++i) if (pinnedMessages.get(i).messageIndex === index) return true
        return false
    }
    function syncPinnedPrimary() {
        pinnedMessageIndex = pinnedMessages.count ? pinnedMessages.get(0).messageIndex : -1
        pinnedMessageVisible = pinnedMessages.count > 0
    }
    function snapshotPinnedMessages() {
        const snapshot = []
        for (let i = 0; i < pinnedMessages.count; ++i) snapshot.push(pinnedMessages.get(i).messageIndex)
        return snapshot
    }
    function togglePinnedMessage(index) {
        if (index < 0 || index >= messages.count) return
        let found = -1
        for (let i = 0; i < pinnedMessages.count; ++i) if (pinnedMessages.get(i).messageIndex === index) { found = i; break }
        if (found >= 0) pinnedMessages.remove(found)
        else pinnedMessages.append({ messageIndex: index })
        syncPinnedPrimary()
    }
    function openPinnedMessage(index) {
        pinnedMessagesPopup.close()
        if (index >= 0 && index < messages.count) messageList.positionViewAtIndex(index, ListView.Center)
    }
    function openSavedMessage(index) {
        if (index < 0 || index >= savedMessages.count) return
        const saved = savedMessages.get(index)
        changeConversation(saved.chatTitle)
        page = "Chat"
        Qt.callLater(function() {
            for (let i = 0; i < messages.count; ++i) {
                const item = messages.get(i)
                if (item.author === saved.author && item.body === saved.body) {
                    messageList.positionViewAtIndex(i, ListView.Center)
                    break
                }
            }
        })
    }
    function calendarDayLabel(offset) {
        const start = calendarWeekStartDate()
        const date = new Date(Date.UTC(start.getUTCFullYear(), start.getUTCMonth(), start.getUTCDate() + calendarOffset * 7 + offset, 12))
        return date.toLocaleString(Qt.locale(currentLocale().replace("-", "_")), "ddd d").toLocaleUpperCase()
    }
    function calendarRangeTitle() {
        const base = calendarWeekStartDate()
        const start = new Date(Date.UTC(base.getUTCFullYear(), base.getUTCMonth(), base.getUTCDate() + calendarOffset * 7, 12))
        const end = new Date(Date.UTC(start.getUTCFullYear(), start.getUTCMonth(), start.getUTCDate() + 6, 12))
        const locale = Qt.locale(currentLocale().replace("-", "_"))
        return start.toLocaleString(locale, "d MMM") + " – " + end.toLocaleString(locale, "d MMM yyyy")
    }
    function calendarDayLongTitle() {
        const base = calendarWeekStartDate()
        const date = new Date(Date.UTC(base.getUTCFullYear(), base.getUTCMonth(), base.getUTCDate() + calendarOffset * 7 + calendarDayOffset, 12))
        return date.toLocaleString(Qt.locale(currentLocale().replace("-", "_")), "dddd, d MMMM yyyy")
    }
    function calendarMonthTitle() {
        const today = calendarTodayDate()
        const date = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth() + calendarMonthOffset, 1, 12))
        return date.toLocaleString(Qt.locale(currentLocale().replace("-", "_")), "MMMM yyyy")
    }
    function calendarMonthGridDate(index) {
        const today = calendarTodayDate()
        const first = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth() + calendarMonthOffset, 1, 12))
        const offset = (first.getUTCDay() - calendarFirstDay() + 7) % 7
        return new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth() + calendarMonthOffset, 1 - offset + index, 12))
    }
    function calendarFirstDay() {
        return currentLocale() === "es" || currentLocale() === "fr" ? 1 : 0
    }
    function calendarWeekStartDate() {
        const today = calendarTodayDate()
        const reference = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth(), today.getUTCDate(), 12))
        const offset = (reference.getUTCDay() - calendarFirstDay() + 7) % 7
        return new Date(Date.UTC(reference.getUTCFullYear(), reference.getUTCMonth(), reference.getUTCDate() - offset, 12))
    }
    function calendarMonthGridDayCount() {
        const today = calendarTodayDate()
        const first = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth() + calendarMonthOffset, 1))
        const offset = (first.getUTCDay() - calendarFirstDay() + 7) % 7
        const days = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth() + calendarMonthOffset + 1, 0)).getUTCDate()
        return Math.ceil((offset + days) / 7) * 7
    }
    function calendarTodayDate() { return new Date(calendarTodayKey + "T12:00:00Z") }
    function calendarEventDayVisible(eventDay, columnDay, eventDate, repeatRule, excludedDates) {
        const start = calendarWeekStartDate()
        const offset = calendarView === "Dia" ? calendarDayOffset : columnDay
        const date = new Date(Date.UTC(start.getUTCFullYear(), start.getUTCMonth(), start.getUTCDate() + calendarOffset * 7 + offset))
        const dateKey = date.toISOString().slice(0, 10)
        if (excludedDates && excludedDates.indexOf("|" + dateKey + "|") >= 0) return false
        if (eventDate && eventDate.length) return dateKey === eventDate
        return false
    }
    function calendarEventDateVisible(eventDay, dayDate, eventDate, repeatRule, excludedDates, eventEndDate, endHour, allDay) {
        if (!dayDate || isNaN(dayDate.getTime())) return false
        const dateKey = dayDate.toISOString().slice(0, 10)
        if (excludedDates && excludedDates.indexOf("|" + dateKey + "|") >= 0) return false
        if (eventDate && eventDate.length) {
            if (dateKey < eventDate) return false
            if (!eventEndDate || !eventEndDate.length) return dateKey === eventDate
            // Graph stores all-day end dates as an exclusive civil boundary.
            if (allDay) return dateKey >= eventDate && dateKey < eventEndDate
            return dateKey >= eventDate && (dateKey < eventEndDate || (dateKey === eventEndDate && endHour !== "00:00"))
        }
        return false
    }
    function calendarWeekdayHeader(index) {
        const date = new Date(Date.UTC(2026, 10, 1 + (calendarFirstDay() + index) % 7, 12))
        return date.toLocaleString(Qt.locale(currentLocale().replace("-", "_")), "ddd").toLocaleUpperCase()
    }
    function moveCalendar(direction) {
        if (calendarView === "Mês") calendarMonthOffset += direction
        else if (calendarView === "Dia") {
            calendarDayOffset += direction
            if (calendarDayOffset < 0) { calendarDayOffset = 6; calendarOffset-- }
            else if (calendarDayOffset > 6) { calendarDayOffset = 0; calendarOffset++ }
        }
        else calendarOffset += direction
    }
    function messageMatchesSearch(author, body, date, hasAttachment) {
        const term = conversationSearchField.text.trim().toLocaleLowerCase()
        const sender = conversationSearchSender.trim().toLocaleLowerCase()
        const textMatch = body.toLocaleLowerCase().includes(term) || author.toLocaleLowerCase().includes(term)
        return term.length >= 2 && textMatch && (!sender.length || author.toLocaleLowerCase().includes(sender))
            && (!conversationSearchAttachments || hasAttachment)
            && (!conversationSearchMentions || body.indexOf("@") >= 0)
            && (!conversationSearchAfter.length || date >= conversationSearchAfter)
            && (!conversationSearchBefore.length || date <= conversationSearchBefore)
    }
    function refreshSearchIndex() {
        globalSearchMessages.clear()
        for (const chatTitle in messageHistory) {
            if (chatTitle === selectedChat) continue
            const items = messageHistory[chatTitle]
            for (let i = 0; i < items.length; ++i) {
                const item = items[i]
                globalSearchMessages.append({ messageId: chatTitle + "::" + i, chatTitle: chatTitle, messageIndex: i, author: item.author, body: item.body, time: item.time, date: item.date || "2026-11-09", mine: item.mine, hasAttachment: item.hasAttachment || false })
            }
        }
        for (let i = 0; i < messages.count; ++i) {
            const item = messages.get(i)
            globalSearchMessages.append({ messageId: selectedChat + "::" + i, chatTitle: selectedChat, messageIndex: i, author: item.author, body: item.body, time: item.time, date: item.date || "2026-11-09", mine: item.mine, hasAttachment: item.hasAttachment || false })
        }
        const query = searchText.trim()
        if (AppBackend.authState === 2 && query.length >= 2) AppBackend.search_calendar_cache(query)
        else { calendarSearchResults.clear(); AppBackend.search_calendar_cache("") }
    }
    function globalSearchMessageMatches(author, body, date, chatTitle) {
        const query = searchText.trim().toLocaleLowerCase()
        const sender = globalSearchSender.trim().toLocaleLowerCase()
        return query.length > 0 && (body.toLocaleLowerCase().includes(query) || author.toLocaleLowerCase().includes(query) || chatTitle.toLocaleLowerCase().includes(query))
            && (!sender.length || author.toLocaleLowerCase().includes(sender))
            && (!globalSearchAfter.length || date >= globalSearchAfter)
            && (!globalSearchBefore.length || date <= globalSearchBefore)
    }
    function globalSearchTextMatches(value) {
        const query = searchText.trim().toLocaleLowerCase()
        return query.length > 0 && String(value).toLocaleLowerCase().includes(query)
    }
    function directoryPersonRole(person) {
        for (let i = 0; i < directoryPeople.count; ++i) if (directoryPeople.get(i).displayName === person) return directoryPeople.get(i).role
        return ""
    }
    function directoryPersonInitials(person) {
        for (let i = 0; i < directoryPeople.count; ++i) if (directoryPeople.get(i).displayName === person) return directoryPeople.get(i).initials
        return "?"
    }
    function directoryPersonTint(person) {
        for (let i = 0; i < directoryPeople.count; ++i) if (directoryPeople.get(i).displayName === person) return directoryPeople.get(i).tint
        return "#7772b4"
    }
    function teamHasMatchingChannel(teamName) {
        for (let i = 0; i < teamChannels.count; ++i) { const channel = teamChannels.get(i); if (channel.teamName === teamName && globalSearchTextMatches(teamName + " " + channel.name)) return true }
        return false
    }
    function teamChannelItems(teamName) {
        const items = []
        for (let i = 0; i < teamChannels.count; ++i) {
            const channel = teamChannels.get(i)
            if (channel.teamName === teamName) items.push({ name: channel.name, description: channel.description, membershipType: channel.membershipType, pinned: channel.pinned, archived: channel.archived })
        }
        items.sort((a, b) => Number(b.pinned) - Number(a.pinned))
        return items
    }
    function teamIndex(teamName) {
        for (let i = 0; i < teams.count; ++i) if (teams.get(i).name === teamName) return i
        return -1
    }
    function toggleTeamExpanded(teamName) { const next = Object.assign({}, collapsedTeamNames); if (next[teamName]) delete next[teamName]; else next[teamName] = true; collapsedTeamNames = next }
    function teamMemberCount() {
        let count = 0
        for (let i = 0; i < teamMemberItems.count; ++i) if (teamMemberItems.get(i).teamName === selectedTeamName) ++count
        return count
    }
    function teamTagIndex(tagId) { for (let i = 0; i < teamTags.count; ++i) if (teamTags.get(i).tagId === tagId && teamTags.get(i).teamName === selectedTeamName) return i; return -1 }
    function teamTagNames() { const names = []; for (let i = 0; i < teamTags.count; ++i) if (teamTags.get(i).teamName === selectedTeamName) names.push(teamTags.get(i).name); return names }
    function teamTagMemberCount(tagId) { let count = 0; for (let i = 0; i < teamTagMembers.count; ++i) if (teamTagMembers.get(i).tagId === tagId) ++count; return count }
    function addTeamTagMember(person) {
        if (!person || !activeTeamTagId || selectedTeamIsArchived()) return
        for (let i = 0; i < teamTagMembers.count; ++i) if (teamTagMembers.get(i).tagId === activeTeamTagId && teamTagMembers.get(i).displayName === person.displayName) { conversationIssue = "Esta pessoa já está nesta marca."; return }
        teamTagMembers.append({ tagId: activeTeamTagId, teamName: selectedTeamName, displayName: person.displayName })
    }
    function removeTeamTag(tagId) {
        const index = teamTagIndex(tagId); if (index < 0) return
        teamTags.remove(index)
        for (let i = teamTagMembers.count - 1; i >= 0; --i) if (teamTagMembers.get(i).tagId === tagId) teamTagMembers.remove(i)
        activeTeamTagId = ""
    }
    function addTeamMemberLocally(person) {
        if (!person) return
        for (let i = 0; i < teamMemberItems.count; ++i) {
            const member = teamMemberItems.get(i)
            if (member.teamName === selectedTeamName && member.displayName === person.displayName) { conversationIssue = "Essa pessoa já pertence à equipe."; return }
        }
        teamMemberItems.append({ teamName: selectedTeamName, displayName: person.displayName, role: "Membro", initials: person.initials, tint: person.tint })
        conversationIssue = person.displayName + " foi adicionado à equipe nesta demonstração local."
    }
    function teamChannelIndex(teamName, channelName) {
        for (let i = 0; i < teamChannels.count; ++i) { const channel = teamChannels.get(i); if (channel.teamName === teamName && channel.name === channelName) return i }
        return -1
    }
    function selectedTeamIsArchived() { const index = teamIndex(selectedTeamName); return index >= 0 && teams.get(index).archived }
    function selectedTeamCan(setting) { const index = teamIndex(selectedTeamName); return index >= 0 && !teams.get(index).archived && teams.get(index)[setting] === true }
    function selectedTeamChannelIsArchived() { const index = teamChannelIndex(selectedTeamName, selectedTeamChannel); return index >= 0 && teamChannels.get(index).archived }
    function selectedTeamChannelMembershipType() { const index = teamChannelIndex(selectedTeamName, selectedTeamChannel); return index >= 0 ? teamChannels.get(index).membershipType : "standard" }
    function selectedTeamChannelDescription() {
        const index = teamChannelIndex(selectedTeamName, selectedTeamChannel)
        return index >= 0 ? teamChannels.get(index).description : "Canal padrão"
    }
    function addTeamPost(body) {
        if (!body || !body.trim()) return
        teamPosts.insert(0, { postId: "post-" + Date.now(), teamName: selectedTeamName, channelName: selectedTeamChannel, author: "Neverson Bento", initials: "NB", time: "Agora", body: body.trim(), reactions: "", replies: "0 respostas", important: false })
    }
    function activeTeamPostIndex() { for (let i = 0; i < teamPosts.count; ++i) if (teamPosts.get(i).postId === activeTeamPostId) return i; return -1 }
    function teamPostReplyLabel(postId) { let count = 0; for (let i = 0; i < teamPostReplies.count; ++i) if (teamPostReplies.get(i).postId === postId) ++count; return window.tr("channel-conversation.replies", "Respostas") + " (" + count + ")" }
    function sendTeamPostReply(body) {
        const clean = body.trim(); if (!clean || !activeTeamPostId) return
        teamPostReplies.append({ postId: activeTeamPostId, author: "Neverson Bento", initials: "NB", time: "Agora", body: clean, reaction: "" })
        const postIndex = activeTeamPostIndex(); if (postIndex >= 0) teamPosts.setProperty(postIndex, "replies", teamPostReplyLabel(activeTeamPostId))
    }
    function toggleTeamPostReaction(index) {
        if (index < 0 || index >= teamPosts.count) return
        teamPosts.setProperty(index, "reactions", teamPosts.get(index).reactions.length ? "" : "👍 1")
    }
    function toggleActiveTeamPostImportant() { const i = activeTeamPostIndex(); if (i >= 0) teamPosts.setProperty(i, "important", !teamPosts.get(i).important) }
    function deleteActiveTeamPost() {
        const i = activeTeamPostIndex(); if (i < 0) return
        const id = teamPosts.get(i).postId; teamPosts.remove(i)
        for (let j = teamPostReplies.count - 1; j >= 0; --j) if (teamPostReplies.get(j).postId === id) teamPostReplies.remove(j)
        activeTeamPostId = ""; conversationIssue = "Publicação e respostas removidas desta demonstração local."
    }
    function toggleTeamChannelPin() {
        const index = teamChannelIndex(selectedTeamName, selectedTeamChannel)
        if (index >= 0) teamChannels.setProperty(index, "pinned", !teamChannels.get(index).pinned)
    }
    function archiveSelectedTeamChannel() {
        const index = teamChannelIndex(selectedTeamName, selectedTeamChannel)
        if (index < 0) return
        const restoring = teamChannels.get(index).archived
        teamChannels.setProperty(index, "archived", !restoring)
        if (!restoring) {
            const activeChannels = teamChannelItems(selectedTeamName).filter((channel) => !channel.archived)
            selectedTeamChannel = activeChannels.length ? activeChannels[0].name : ""
        }
        conversationIssue = restoring ? "Canal restaurado nesta demonstração local." : "Canal arquivado nesta demonstração local."
    }
    function deleteSelectedTeamChannel() {
        const index = teamChannelIndex(selectedTeamName, selectedTeamChannel)
        if (index < 0) return
        teamChannels.remove(index)
        selectedTeamChannel = teamChannelItems(selectedTeamName).length ? teamChannelItems(selectedTeamName)[0].name : ""
        conversationIssue = "Canal excluído nesta demonstração local."
    }
    function globalSearchResultCount() {
        if (searchText.trim().length === 0) return 0
        let count = 0
        if (["all", "messages"].includes(globalSearchCategory)) {
            for (let i = 0; i < globalSearchMessages.count; ++i) {
                const item = globalSearchMessages.get(i)
                if (globalSearchMessageMatches(item.author, item.body, item.date, item.chatTitle)) ++count
            }
        }
        if (["all", "files", "images"].includes(globalSearchCategory)) for (let i = 0; i < sharedFiles.count; ++i) {
            const item = sharedFiles.get(i)
            if ((globalSearchCategory === "all" || globalSearchCategory === "files" && item.category !== "Imagem" || globalSearchCategory === "images" && item.category === "Imagem") && globalSearchTextMatches(item.fileName)) ++count
        }
        if (["all", "groups"].includes(globalSearchCategory)) for (let i = 0; i < conversations.count; ++i) {
            const item = conversations.get(i)
            const eligible = item.group
            if (eligible && globalSearchTextMatches(item.title)) ++count
        }
        if (["all", "people"].includes(globalSearchCategory)) for (let i = 0; i < directoryPeople.count; ++i) {
            const item = directoryPeople.get(i)
            if (globalSearchTextMatches(item.displayName + " " + item.role)) ++count
        }
        if (["all", "meetings"].includes(globalSearchCategory)) for (let i = 0; i < calendarSearchResults.count; ++i) {
            const item = calendarSearchResults.get(i)
            if (globalSearchTextMatches(item.title) || globalSearchTextMatches(item.people)) ++count
        }
        if (["all", "channels"].includes(globalSearchCategory)) for (let i = 0; i < teams.count; ++i) {
            const teamName = teams.get(i).name
            if (globalSearchTextMatches(teamName)) ++count
            for (let j = 0; j < teamChannels.count; ++j) { const channel = teamChannels.get(j); if (channel.teamName === teamName && globalSearchTextMatches(teamName + " " + channel.name)) ++count }
        }
        return count
    }
    function countMessageSearchMatches() {
        let count = 0
        for (let i = 0; i < messages.count; ++i) {
            const item = messages.get(i)
            if (messageMatchesSearch(item.author, item.body, item.date, item.hasAttachment)) ++count
        }
        return count
    }
    function changeConversation(title, requestedChatId) {
        let targetChatId = requestedChatId || ""
        if (AppBackend.authState === 2 && !targetChatId) {
            for (let i = 0; i < conversations.count; ++i) {
                if (conversations.get(i).title === title) {
                    targetChatId = conversations.get(i).chatId
                    break
                }
            }
        }
        if (title === selectedChat
                && (AppBackend.authState !== 2 || targetChatId === backendSelectedChatId)) return
        if (AppBackend.authState === 2) delete messageHistory[selectedChat]
        else messageHistory[selectedChat] = snapshotCurrentMessages()
        pinnedMessageHistory[selectedChat] = snapshotPinnedMessages()
        messageListOlderPageArmed = false
        composerContextRevision++
        selectedChat = title
        refreshChatMembers(title, targetChatId)
        selectedTab = "chat"
        conversationSearchTerm = ""
        composer.clear()
        pendingAttachmentPath = ""
        pendingAttachmentName = ""
        pendingAttachmentKind = ""
        messages.clear()
        messageWindowHasOlder = false
        messageWindowHasNewer = false
        if (AppBackend.authState === 2) {
            if (targetChatId.length) {
                backendSelectedChatId = targetChatId
                for (let index = 0; index < conversations.count; index++) {
                    if (conversations.get(index).chatId !== targetChatId) continue
                    conversations.setProperty(index, "unread", "")
                    conversations.setProperty(index, "unreadKnown", true)
                    break
                }
                AppBackend.select_chat(targetChatId)
            }
            pinnedMessages.clear()
            syncPinnedPrimary()
            return
        }
        const history = messageHistory[title]
        if (clearedChatHistory[title]) {
            // An intentionally cleared conversation stays empty until the user writes again.
        } else if (history && history.length) {
            for (const item of history) messages.append(item)
        } else {
            const idx = chatIndex(title)
            const chat = idx >= 0 ? conversations.get(idx) : { initials: title.slice(0, 2).toUpperCase(), tint: "#7772b4" }
            const initialMessages = ChatListMockData.initialMessagesFor(title, chat.initials, chat.tint)
            for (const item of initialMessages) messages.append(item)
        }
        pinnedMessages.clear()
        const priorPins = pinnedMessageHistory[title]
        if (priorPins) {
            for (const index of priorPins) if (index >= 0 && index < messages.count) pinnedMessages.append({ messageIndex: index })
        } else if (messages.count > 0 && /Devs Sem Líderes/.test(title)) pinnedMessages.append({ messageIndex: messages.count - 1 })
        syncPinnedPrimary()
    }
    function sendMessage(mentions) {
        const outgoingMentions = Array.isArray(mentions) ? mentions : []
        let body = composer.text.trim()
        if (outgoingMentions.length) body = composer.text
        if (!body.length && !pendingAttachmentName.length) return
        if (AppBackend.authState === 2) {
            if (pendingAttachmentName.length) {
                if (outgoingMentions.length) {
                    conversationIssue = "Envie menções e arquivos em mensagens separadas."
                    return
                }
                if (!pendingAttachmentPath.length) {
                    conversationIssue = "O envio de arquivos comuns ainda não está integrado. Remova o anexo ou selecione uma imagem."
                    return
                }
            }
            if (!backendSelectedChatId.length) {
                conversationIssue = "Selecione uma conversa antes de enviar a mensagem."
                return
            }
            const chatId = backendSelectedChatId
            const title = selectedChat
            const attachmentName = pendingAttachmentName
            const attachmentPath = pendingAttachmentPath
            const attachmentKind = pendingAttachmentKind
            const mentionsToSend = outgoingMentions.slice()
            const isImportant = importantDraft
            const clientMessageId = AppBackend.create_client_message_id()
            appendOptimisticMessage(clientMessageId, chatId, title, body, mentionsToSend, isImportant, attachmentName, attachmentPath, attachmentKind)

            // Match React: acknowledge locally and clear the composer before the
            // network task completes. Delivery state is reconciled separately.
            composer.clear()
            messageComposer.clearOutgoingMentions()
            draft = ""
            pendingAttachmentPath = ""
            pendingAttachmentName = ""
            pendingAttachmentKind = ""
            importantDraft = false
            formattingOpen = false
            emojiPickerOpen = false
            try {
                if (attachmentPath.length && attachmentKind === "image")
                    AppBackend.send_image_message(chatId, body, attachmentPath, isImportant, clientMessageId)
                else if (attachmentPath.length)
                    AppBackend.send_file_message(chatId, body, attachmentPath, isImportant, clientMessageId)
                else
                    AppBackend.send_message(chatId, body, JSON.stringify(mentionsToSend), isImportant, clientMessageId)
            } catch (error) {
                reconcileOptimisticMessage(JSON.stringify({ clientMessageId: clientMessageId, failed: true }))
                conversationIssue = String(error)
            }
            return
        }
        if (!body.length) body = "Arquivo compartilhado: " + pendingAttachmentName
        const message = { author: "Neverson Bento", initials: "NB", tint: "#52a788", time: Qt.formatTime(new Date(), "hh:mm"), date: Qt.formatDate(new Date(), "yyyy-MM-dd"), body: body, contentJson: pendingAttachmentName.length ? JSON.stringify({ blocks: [], attachments: [{ name: pendingAttachmentName, contentType: "application/octet-stream" }] }) : "", mine: true, reaction: "", hasAttachment: pendingAttachmentName.length > 0, important: importantDraft }
        messages.append(message)
        clearedChatHistory[selectedChat] = false
        messageHistory[selectedChat] = snapshotCurrentMessages()
        mirrorMessageToDetachedWindow(selectedChat, message)
        for (let i = 0; i < conversations.count; ++i) {
            if (conversations.get(i).title === selectedChat) {
                conversations.setProperty(i, "preview", window.tr("chat-preview.you", "Você") + ": " + body)
                conversations.setProperty(i, "time", "agora")
                break
            }
        }
        composer.clear()
        pendingAttachmentName = ""
        pendingAttachmentPath = ""
        pendingAttachmentKind = ""
        importantDraft = false
        scrollMessageListToLatest()
    }
    function wrapComposerSelection(openMarker, closeMarker) {
        const start = composer.selectionStart
        const end = composer.selectionEnd
        const selected = composer.selectedText || "texto"
        composer.remove(start, end)
        composer.insert(start, openMarker + selected + closeMarker)
        composer.select(start + openMarker.length, start + openMarker.length + selected.length)
        composer.forceActiveFocus()
    }
    palette.window: designTheme.appBg
    palette.windowText: designTheme.appText
    palette.base: designTheme.surface1
    palette.alternateBase: designTheme.surface2
    palette.text: designTheme.appText
    palette.button: designTheme.surface2
    palette.buttonText: designTheme.appText
    palette.highlight: designTheme.brand
    palette.highlightedText: designTheme.textOnAccent
    palette.placeholderText: designTheme.muted
}
