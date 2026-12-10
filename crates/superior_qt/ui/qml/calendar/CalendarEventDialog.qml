import QtQuick
import QtQuick.Controls
import QtQuick.Effects
import QtQuick.Layouts
import QtQuick.Shapes
import "../"

Popup {
    id: root

    property var hostItem: null
    required property var theme
    required property var catalog
    required property string eventTitle
    required property string eventTime
    required property string eventDate
    required property string attendeesSummary
    property string chatTarget: ""
    property string joinUrl: ""
    readonly property string effectiveJoinUrl: root.cancelled ? "" : root.joinUrl
    property string location: ""
    property string description: ""
    property string organizerName: ""
    property string eventId: ""
    property bool cancelled: false
    property string response: "none"
    property string repeatRule: "none"
    property bool isOrganizer: false
    property bool allDay: false
    property string comment: ""
    property bool sendEmail: true
    property bool expanded: false
    property bool moreOpen: false
    property bool participantsOpen: false
    property bool attendeesLoading: false
    property var attendees: []
    property bool attendeesHidden: false
    property bool attendeesTruncated: false
    property string seriesMasterId: ""
    property string replyScope: "occurrence"
    property string attendeeIssue: ""
    readonly property real cornerRadius: root.theme.calendarPopoverRadius
    readonly property int acceptedCount: root.attendees.filter(function(a) { return a.response === "accepted" }).length
    readonly property int declinedCount: root.attendees.filter(function(a) { return a.response === "declined" }).length
    readonly property int noReplyCount: root.attendees.filter(function(a) { return !a.response || a.response === "none" || a.response === "notResponded" }).length
    readonly property string attendeesStatus: root.attendeesLoading ? (root.catalog["calendar.eventPopover.loading"] || "Carregando participantes…") : root.attendeeIssue.length ? root.attendeeIssue : root.attendeesHidden ? "A lista de participantes foi ocultada pelo organizador." : root.attendees.length ? root.acceptedCount + " " + (root.catalog["calendar.eventPopover.accepted"] || "aceitaram") + (root.declinedCount ? ", " + root.declinedCount + " " + (root.catalog["calendar.eventPopover.declined"] || "recusaram") : "") + (root.noReplyCount ? ", " + (root.catalog["calendar.eventPopover.noReply"] || "sem resposta") + " " + root.noReplyCount : "") + (root.attendeesTruncated ? " · " + (root.catalog["calendar-dialog.truncatedAttendees"] || "Exibindo os primeiros 500 participantes.") : "") : ""

    signal joinRequested(string title)
    signal chatRequested(string title, string conversationTitle)
    signal responseRequested(string title, string response, string comment, bool sendEmail, string eventId)
    signal moreActionRequested(string title, string action)

    parent: root.hostItem
    z: 110
    focus: true
    modal: false
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
    width: Math.min(root.expanded ? 560 : 400, root.hostItem ? root.hostItem.width - 24 : 400)
    padding: 0
    height: Math.min(root.hostItem ? root.hostItem.height - 24 : 640, Math.max(250, contentItem.implicitHeight))
    background: Item {
        RectangularShadow {
            anchors.fill: popupSurface
            radius: root.cornerRadius
            blur: 60
            spread: -12
            offset: Qt.vector2d(0, 25)
            color: Qt.rgba(0, 0, 0, 0.25)
            cached: true
        }
        Rectangle {
            id: popupSurface
            anchors.fill: parent
            radius: root.cornerRadius
            color: root.theme.calendarPopoverBackground
            border.color: root.theme.line
            border.width: 1
            antialiasing: true
        }
        Shape {
            id: popupAccent
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            height: root.theme.calendarPopoverAccentHeight
            antialiasing: true
            readonly property real stripeHeight: height
            readonly property real inset: root.cornerRadius - Math.sqrt(root.cornerRadius * root.cornerRadius - (root.cornerRadius - stripeHeight) * (root.cornerRadius - stripeHeight))
            readonly property real startAngle: Math.atan2(stripeHeight - root.cornerRadius, inset - root.cornerRadius)
            readonly property real curveAngle: -Math.PI / 2 - startAngle
            readonly property real controlLength: 4 / 3 * root.cornerRadius * Math.tan(curveAngle / 4)
            readonly property real tangentX: -Math.sin(startAngle)
            readonly property real tangentY: Math.cos(startAngle)
            ShapePath {
                fillColor: root.theme.brandBright
                strokeColor: "transparent"
                startX: popupAccent.inset
                startY: popupAccent.height
                PathCubic {
                    control1X: popupAccent.inset + popupAccent.controlLength * popupAccent.tangentX
                    control1Y: popupAccent.height + popupAccent.controlLength * popupAccent.tangentY
                    control2X: root.cornerRadius - popupAccent.controlLength
                    control2Y: 0
                    x: root.cornerRadius
                    y: 0
                }
                PathLine { x: popupAccent.width - root.cornerRadius; y: 0 }
                PathCubic {
                    control1X: popupAccent.width - root.cornerRadius + popupAccent.controlLength
                    control1Y: 0
                    control2X: popupAccent.width - popupAccent.inset - popupAccent.controlLength * popupAccent.tangentX
                    control2Y: popupAccent.height - popupAccent.controlLength * -popupAccent.tangentY
                    x: popupAccent.width - popupAccent.inset
                    y: popupAccent.height
                }
                PathLine { x: popupAccent.inset; y: popupAccent.height }
            }
        }
    }

    enter: Transition {
        ParallelAnimation {
            NumberAnimation { property: "opacity"; from: 0; to: 1; duration: 150; easing.type: Easing.OutCubic }
            NumberAnimation { property: "scale"; from: 0.99; to: 1; duration: 160; easing.type: Easing.OutCubic }
        }
    }
    exit: Transition {
        ParallelAnimation {
            NumberAnimation { property: "opacity"; to: 0; duration: 100; easing.type: Easing.InCubic }
            NumberAnimation { property: "scale"; to: 0.99; duration: 100; easing.type: Easing.InCubic }
        }
    }

    contentItem: ColumnLayout {
        id: popoverContent
        width: root.width
        spacing: 0
        ScrollView {
            id: detailScroll
            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: availableWidth
            clip: true
            ColumnLayout {
                id: detailsColumn
                width: detailScroll.availableWidth
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true; Layout.leftMargin: 20; Layout.rightMargin: 16; Layout.topMargin: 16; Layout.bottomMargin: 14; spacing: 8
                    Text { text: root.eventTitle; color: root.theme.appText; font.family: root.theme.chatFontFamily; font.pixelSize: root.theme.calendarPopoverTitleSize; font.weight: Font.DemiBold; lineHeight: root.theme.calendarPopoverTitleLineHeight; lineHeightMode: Text.FixedHeight; font.letterSpacing: 0; Layout.fillWidth: true; wrapMode: Text.Wrap }
                    ToolButton {
                        id: expandButton
                        implicitWidth: 32; implicitHeight: 32; padding: 0; hoverEnabled: true
                        icon.source: "../assets/fluent/MaximizeRegular-" + (root.theme.dark ? "muted" : "dark") + ".svg"
                        icon.width: 17; icon.height: 17; display: AbstractButton.IconOnly
                        background: Rectangle { radius: 6; color: expandButton.hovered ? root.theme.surface3 : "transparent" }
                        ToolTip.text: root.catalog[root.expanded ? "calendar.eventPopover.shrink" : "calendar.eventPopover.expandShort"] || (root.expanded ? "Reduzir" : "Expandir")
                        onClicked: root.expanded = !root.expanded
                    }
                }
                RowLayout {
                    visible: root.effectiveJoinUrl.length > 0 || root.chatTarget.length > 0
                    Layout.fillWidth: true; Layout.leftMargin: 16; Layout.rightMargin: 16; Layout.bottomMargin: 12; spacing: 8
                    Button {
                        id: joinButton
                        visible: root.effectiveJoinUrl.length > 0
                        text: root.catalog["calendar.eventPopover.join"] || "Participar"
                        implicitHeight: 36; leftPadding: 12; rightPadding: 12; hoverEnabled: true
                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                        background: Rectangle { radius: 6; color: joinButton.hovered ? root.theme.surface3 : root.theme.surface1; border.color: root.theme.line }
                        contentItem: RowLayout {
                            spacing: 8
                            FluentIcon { name: "VideoRegular"; tone: "muted"; iconSize: 15 }
                            Text { text: joinButton.text; color: root.theme.appText; font.family: root.theme.chatFontFamily; font.pixelSize: 12; font.weight: Font.Medium }
                        }
                        onClicked: root.joinRequested(root.eventTitle)
                    }
                    Button {
                        id: chatButton
                        visible: root.chatTarget.length > 0
                        text: root.catalog["calendar.eventPopover.chat"] || "Abrir conversa"
                        implicitHeight: 36; leftPadding: 12; rightPadding: 12; hoverEnabled: true
                        HoverHandler { cursorShape: Qt.PointingHandCursor }
                        background: Rectangle { radius: 6; color: chatButton.hovered ? root.theme.surface3 : root.theme.surface1; border.color: root.theme.line }
                        contentItem: RowLayout {
                            spacing: 8
                            FluentIcon { name: "ChatEmptyRegular"; tone: "muted"; iconSize: 15 }
                            Text { text: chatButton.text; color: root.theme.appText; font.family: root.theme.chatFontFamily; font.pixelSize: 12; font.weight: Font.Medium }
                        }
                        onClicked: root.chatRequested(root.eventTitle, root.chatTarget)
                    }
                    Item { Layout.fillWidth: true }
                }
                Rectangle { Layout.fillWidth: true; Layout.leftMargin: 20; Layout.rightMargin: 20; Layout.preferredHeight: 1; color: root.theme.line }
                RowLayout {
                    Layout.fillWidth: true; Layout.leftMargin: 20; Layout.rightMargin: 20; spacing: 8
                    Layout.topMargin: 12; Layout.bottomMargin: 12
                    Item { Layout.preferredWidth: 28; Layout.preferredHeight: 17; FluentIcon { anchors.centerIn: parent; name: "ClockRegular"; tone: "muted"; iconSize: 17 } }
                    ColumnLayout {
                        Layout.fillWidth: true; spacing: 4
                        Text { text: root.allDay ? root.eventDate + " · " + (root.catalog["calendar.eventPopover.allDay"] || "Dia todo") : root.eventDate + " " + root.eventTime; color: root.theme.appText; font.family: root.theme.chatFontFamily; font.pixelSize: 13; lineHeight: root.theme.calendarPopoverBodyLineHeight; lineHeightMode: Text.FixedHeight; font.capitalization: Font.Capitalize; Layout.fillWidth: true; wrapMode: Text.Wrap }
                        RowLayout {
                            visible: root.repeatRule !== "none"; spacing: 5
                            FluentIcon { name: "ArrowClockwiseRegular"; tone: "muted"; iconSize: 12 }
                            Text { text: root.catalog["calendar.eventPopover.series"] || "Série"; color: root.theme.muted; font.family: root.theme.chatFontFamily; font.pixelSize: root.theme.calendarPopoverMetaSize; lineHeight: root.theme.calendarPopoverMetaLineHeight; lineHeightMode: Text.FixedHeight }
                        }
                    }
                }
                Rectangle { Layout.fillWidth: true; Layout.leftMargin: 20; Layout.rightMargin: 20; Layout.preferredHeight: 1; color: root.theme.line }
                DetailRow {
                    iconName: "LocationRegular"
                    text: root.location.length ? root.location : (root.catalog["calendar.eventPopover.noLocation"] || "Local não informado")
                }
                Rectangle { Layout.fillWidth: true; Layout.leftMargin: 20; Layout.rightMargin: 20; Layout.preferredHeight: 1; color: root.theme.line }
                DetailRow {
                    iconName: "ChatEmptyRegular"
                    text: root.isOrganizer ? (root.catalog["calendar.eventPopover.organized"] || "Você organizou esta reunião.") : root.organizerName + " " + (root.catalog["calendar.eventPopover.invited"] || "convidou você.")
                    extraText: root.attendeesStatus
                }
                Item {
                    visible: root.attendees.length > 0
                    Layout.fillWidth: true
                    Layout.leftMargin: 20; Layout.rightMargin: 20
                    Layout.preferredHeight: visible ? 17 + participantsContent.implicitHeight : 0
                    Rectangle { anchors.left: parent.left; anchors.right: parent.right; height: 1; color: root.theme.line }
                    ColumnLayout {
                        id: participantsContent
                        anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top
                        anchors.topMargin: 9
                        spacing: 8
                        Button {
                            id: participantsToggle
                            Layout.fillWidth: true
                            implicitHeight: 16; padding: 0; hoverEnabled: true
                            text: (root.catalog["calendar.eventPopover.participants"] || "Participantes") + " (" + root.attendees.length + ")"
                            background: Item { }
                            contentItem: Text { text: participantsToggle.text; color: root.theme.brandBright; font.family: root.theme.chatFontFamily; font.pixelSize: 12; font.weight: Font.Medium; verticalAlignment: Text.AlignVCenter }
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            onClicked: root.participantsOpen = !root.participantsOpen
                        }
                        ListView {
                            id: participantList
                            visible: root.participantsOpen
                            Layout.fillWidth: true
                            Layout.preferredHeight: visible ? Math.min(contentHeight, 112) : 0
                            implicitHeight: contentHeight
                            clip: true
                            spacing: 4
                            model: root.attendees.slice(0, root.expanded ? root.attendees.length : 20)
                            delegate: RowLayout {
                                required property var modelData
                                width: ListView.view.width; height: 16; spacing: 8
                                Text { Layout.fillWidth: true; text: modelData.name || modelData.email || root.catalog["calendar.eventPopover.attendeeFallback"] || "Participante"; color: root.theme.muted; font.family: root.theme.chatFontFamily; font.pixelSize: 12; elide: Text.ElideRight }
                                Text {
                                    text: modelData.response === "accepted" ? (root.catalog["calendar.eventPopover.responseAccepted"] || "Aceito") : modelData.response === "declined" ? (root.catalog["calendar.eventPopover.responseDeclined"] || "Recusado") : root.catalog["calendar.eventPopover.responseNoReply"] || "Sem resposta"
                                    color: root.theme.muted; font.family: root.theme.chatFontFamily; font.pixelSize: 12
                                }
                            }
                        }
                    }
                }
                Rectangle { Layout.fillWidth: true; Layout.leftMargin: 20; Layout.rightMargin: 20; Layout.preferredHeight: 1; color: root.theme.line }
                DetailRow {
                    iconName: "CalendarClockRegular"
                    text: root.description.length ? root.description : (root.catalog["calendar.eventPopover.description"] || "Nenhuma descrição foi fornecida para este evento.")
                    muted: true
                }
                Rectangle { visible: root.canRespond; Layout.fillWidth: true; Layout.leftMargin: 20; Layout.rightMargin: 20; Layout.preferredHeight: 1; color: root.theme.line }
                ColumnLayout {
                    visible: root.canRespond
                    Layout.fillWidth: true; Layout.leftMargin: 20; Layout.rightMargin: 20; Layout.topMargin: 12; Layout.bottomMargin: 16; spacing: 9
                    RowLayout {
                        visible: root.repeatRule !== "none"
                        Layout.fillWidth: true
                        Text { text: root.catalog["calendar.eventPopover.replyTo"] || "Responder para"; color: root.theme.muted; font.family: root.theme.chatFontFamily; font.pixelSize: 12; Layout.fillWidth: true }
                        ComboBox {
                            id: replyScopeBox
                            implicitWidth: 128; implicitHeight: 32
                            model: root.seriesMasterId.length ? [root.catalog["calendar.eventPopover.occurrence"] || "Esta ocorrência", root.catalog["calendar.eventPopover.wholeSeries"] || "Toda a série"] : [root.catalog["calendar.eventPopover.occurrence"] || "Esta ocorrência"]
                            currentIndex: root.replyScope === "series" ? 1 : 0
                            onActivated: function(index) { root.replyScope = index === 1 ? "series" : "occurrence" }
                            contentItem: Text { leftPadding: 8; text: replyScopeBox.displayText; color: root.theme.appText; font.family: root.theme.chatFontFamily; font.pixelSize: 12; verticalAlignment: Text.AlignVCenter; elide: Text.ElideRight }
                            indicator: FluentIcon { x: replyScopeBox.width - width - 8; y: (replyScopeBox.height - height) / 2; name: "ChevronDownRegular"; tone: "muted"; iconSize: 14 }
                            background: Rectangle { radius: root.theme.calendarPopoverControlRadius; color: replyScopeBox.hovered ? root.theme.surface3 : root.theme.surface1; border.color: replyScopeBox.activeFocus ? root.theme.brandBright : root.theme.line }
                        }
                    }
                    RowLayout {
                        id: responseRow
                        Layout.fillWidth: true
                        spacing: 8
                        property bool pointerHover: false
                        HoverHandler { cursorShape: Qt.PointingHandCursor; onHoveredChanged: responseRow.pointerHover = hovered }
                        CheckBox {
                            id: sendEmailCheck
                            Layout.preferredWidth: root.theme.calendarPopoverCheckboxSize; Layout.preferredHeight: root.theme.calendarPopoverCheckboxSize
                            text: root.catalog["calendar.eventPopover.sendEmail"] || "Enviar resposta ao organizador por e-mail"
                            checked: root.sendEmail
                            padding: 0; leftPadding: 0; rightPadding: 0
                            hoverEnabled: true
                            onToggled: root.sendEmail = checked
                            indicator: Rectangle {
                                implicitWidth: root.theme.calendarPopoverCheckboxSize; implicitHeight: root.theme.calendarPopoverCheckboxSize; x: 0; y: (sendEmailCheck.height - height) / 2
                                radius: 3
                                color: sendEmailCheck.checked ? root.theme.brand : root.theme.surface1
                                border.width: 1
                                border.color: sendEmailCheck.activeFocus ? root.theme.brandBright : (responseRow.pointerHover ? root.theme.muted : root.theme.line)
                                FluentIcon { anchors.centerIn: parent; visible: sendEmailCheck.checked; name: "CheckmarkRegular"; tone: "light"; iconSize: 10 }
                            }
                            contentItem: Item { }
                        }
                        Text {
                            Layout.fillWidth: true
                            text: sendEmailCheck.text; color: root.theme.appText
                            font.family: root.theme.chatFontFamily; font.pixelSize: 12
                            verticalAlignment: Text.AlignVCenter; wrapMode: Text.Wrap
                            MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: sendEmailCheck.toggle() }
                        }
                    }
                    TextField {
                        Layout.fillWidth: true; implicitHeight: 36; maximumLength: 500
                        id: responseMessage
                        placeholderText: root.catalog["calendar.eventPopover.addMessage"] || "Adicionar mensagem"
                        text: root.comment; onTextEdited: root.comment = text
                        color: root.theme.appText; placeholderTextColor: root.theme.muted
                        font.family: root.theme.chatFontFamily; font.pixelSize: 12; leftPadding: 10; rightPadding: 10
                        background: Rectangle { radius: root.theme.calendarPopoverControlRadius; color: root.theme.surface1; border.color: responseMessage.activeFocus ? root.theme.brandBright : root.theme.line }
                    }
                    RowLayout {
                        Layout.fillWidth: true; spacing: 8
                        Button {
                            id: acceptButton
                            text: root.catalog["calendar.eventPopover.accept"] || "Aceitar"
                            implicitHeight: 36; leftPadding: 12; rightPadding: 12; hoverEnabled: true
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            background: Rectangle { radius: 6; color: acceptButton.hovered ? root.theme.surface3 : root.theme.surface1; border.color: root.theme.line }
                            contentItem: RowLayout {
                                spacing: 8
                                FluentIcon { name: "CheckmarkRegular"; tone: "good"; iconSize: 15 }
                                Text { text: acceptButton.text; color: root.theme.appText; font.family: root.theme.chatFontFamily; font.pixelSize: 12; font.weight: Font.Medium }
                            }
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            onClicked: { root.responseRequested(root.eventTitle, "accepted", root.comment, root.sendEmail, root.replyScope === "series" ? root.seriesMasterId : root.eventId); root.close() }
                        }
                        Button {
                            id: declineButton
                            text: root.catalog["calendar.eventPopover.decline"] || "Recusar"
                            implicitHeight: 36; leftPadding: 12; rightPadding: 12; hoverEnabled: true
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            background: Rectangle { radius: 6; color: declineButton.hovered ? root.theme.surface3 : root.theme.surface1; border.color: root.theme.line }
                            contentItem: RowLayout {
                                spacing: 8
                                FluentIcon { name: "DismissRegular"; tone: "danger"; iconSize: 15 }
                                Text { text: declineButton.text; color: root.theme.appText; font.family: root.theme.chatFontFamily; font.pixelSize: 12; font.weight: Font.Medium }
                            }
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            onClicked: { root.responseRequested(root.eventTitle, "declined", root.comment, root.sendEmail, root.replyScope === "series" ? root.seriesMasterId : root.eventId); root.close() }
                        }
                        Item { Layout.fillWidth: true }
                        Button {
                            id: responseMoreButton
                            implicitWidth: 36; implicitHeight: 36; padding: 0; hoverEnabled: true
                            background: Rectangle { radius: 6; color: responseMoreButton.hovered ? root.theme.surface3 : root.theme.surface1; border.color: root.theme.line }
                            contentItem: FluentIcon { anchors.centerIn: parent; name: "MoreHorizontalRegular"; tone: "muted"; iconSize: 17 }
                            ToolTip.text: root.catalog["calendar.eventPopover.more"] || "Mais opções"
                            HoverHandler { cursorShape: Qt.PointingHandCursor }
                            onClicked: root.moreOpen = !root.moreOpen
                        }
                    }
                }
            }
        }
    }

    Popup {
        id: morePopup
        parent: root.hostItem
        visible: root.visible && root.moreOpen
        x: Math.max(8, Math.min(root.hostItem.width - width - 8, root.x + root.width - 20 - width))
        y: Math.max(8, root.y + responseMoreButton.mapToItem(root.contentItem, 0, 0).y - height - 4)
        width: 192; padding: 4
        closePolicy: Popup.CloseOnPressOutside | Popup.CloseOnEscape
        onClosed: root.moreOpen = false
        background: Item {
            RectangularShadow { anchors.fill: moreMenuSurface; radius: 6; blur: 30; spread: -6; offset: Qt.vector2d(0, 12); color: Qt.rgba(0, 0, 0, 0.25); cached: true }
            Rectangle { id: moreMenuSurface; anchors.fill: parent; radius: 6; color: root.theme.chatMenuBackground; border.color: root.theme.line; antialiasing: true }
        }
        enter: Transition { NumberAnimation { property: "opacity"; from: 0; to: 1; duration: 130; easing.type: Easing.OutCubic } }
        exit: Transition { NumberAnimation { property: "opacity"; to: 0; duration: 90; easing.type: Easing.InCubic } }
        contentItem: ColumnLayout {
            spacing: 0
            Repeater {
                model: [root.catalog["calendar.eventPopover.maybe"] || "Talvez", root.catalog["calendar.eventPopover.transcripts"] || "Transcrições", root.catalog["calendar.eventPopover.attendance"] || "Relatório de presença", root.catalog["calendar.eventPopover.edit"] || "Editar", root.catalog["calendar.eventPopover.delete"] || "Excluir"]
                delegate: Button {
                    id: moreActionRow
                    required property string modelData
                    required property int index
                    visible: index === 0 || (root.joinUrl.length > 0 && (index === 1 || index === 2)) || (root.isOrganizer && index >= 3)
                    Layout.fillWidth: true; implicitHeight: 36; padding: 8; hoverEnabled: true
                    HoverHandler { cursorShape: Qt.PointingHandCursor }
                    background: Rectangle { radius: 4; color: moreActionRow.hovered ? root.theme.surface2 : "transparent" }
                    contentItem: RowLayout {
                        spacing: 8
                        FluentIcon { visible: index === 0; name: "SendRegular"; tone: "muted"; iconSize: 13 }
                        Text { Layout.fillWidth: true; text: modelData; color: index === 4 ? root.theme.danger : root.theme.appText; font.family: root.theme.chatFontFamily; font.pixelSize: 12; horizontalAlignment: Text.AlignLeft; verticalAlignment: Text.AlignVCenter }
                    }
                    onClicked: {
                        const action = index === 0 ? "maybe" : index === 1 ? "transcript" : index === 2 ? "attendance" : index === 3 ? "edit" : "delete"
                        root.moreOpen = false
                        if (action === "maybe") root.responseRequested(root.eventTitle, "tentativelyAccepted", root.comment, root.sendEmail, root.replyScope === "series" ? root.seriesMasterId : root.eventId)
                        else root.moreActionRequested(root.eventTitle, action)
                    }
                }
            }
        }
    }

    property bool canRespond: !root.isOrganizer && !root.cancelled && ["accepted", "tentativelyAccepted", "declined", "notResponded"].indexOf(root.response) >= 0

    component DetailRow: RowLayout {
        id: detailRowRoot
        required property string iconName
        required property string text
        property string extraText: ""
        property bool muted: false
        Layout.fillWidth: true; Layout.leftMargin: 20; Layout.rightMargin: 20; Layout.topMargin: 12; Layout.bottomMargin: 12; spacing: 8
        Item { Layout.preferredWidth: 28; Layout.preferredHeight: 17; FluentIcon { anchors.centerIn: parent; name: detailRowRoot.iconName; tone: "muted"; iconSize: 17 } }
        ColumnLayout {
            Layout.fillWidth: true; spacing: 4
            Text { text: detailRowRoot.text; color: detailRowRoot.muted ? root.theme.muted : root.theme.appText; font.family: root.theme.chatFontFamily; font.pixelSize: 13; lineHeight: root.theme.calendarPopoverBodyLineHeight; lineHeightMode: Text.FixedHeight; Layout.fillWidth: true; wrapMode: Text.Wrap }
            Text { visible: detailRowRoot.extraText.length > 0; text: detailRowRoot.extraText; color: root.theme.muted; font.family: root.theme.chatFontFamily; font.pixelSize: root.theme.calendarPopoverMetaSize; lineHeight: root.theme.calendarPopoverMetaLineHeight; lineHeightMode: Text.FixedHeight; Layout.fillWidth: true; wrapMode: Text.Wrap }
        }
    }
}
