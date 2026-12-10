pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import ".."

Popup {
    id: root

    x: parent ? parent.width - width : 0
    y: 45
    width: parent ? Math.min(parent.width > 1250 ? 330 : 360, parent.width * 0.88) : 330
    height: parent ? parent.height - y : 720
    padding: 0
    modal: false
    focus: false
    closePolicy: Popup.CloseOnPressOutside | Popup.CloseOnEscape
    property bool dark: true
    property string themeVariant: "dark"
    property var catalog: ({})
    property color panelColor: designTheme.surface1
    property color surfaceColor: designTheme.surface2
    property color textColor: designTheme.appText
    property color mutedColor: designTheme.muted
    property color lineColor: designTheme.line
    property color brandColor: designTheme.brandBright
    property real dockX: parent ? parent.width - width : 0
    property real motionOffset: 0
    property string activeTab: "calls"
    property string activeFilter: "all"
    property string todayLabel: Qt.locale("pt_BR").toString(new Date(), "dddd, d 'de' MMMM").toLocaleLowerCase()
    signal openCalendarRequested()
    signal openChatRequested(string chatTitle)
    signal joinMeetingRequested(string meetingTitle)

    function tr(key, fallback) { return catalog && catalog[key] ? catalog[key] : fallback }

    enter: Transition {
        ParallelAnimation {
            NumberAnimation { target: root; property: "x"; from: root.dockX + 8; to: root.dockX; duration: 300; easing.type: Easing.BezierSpline; easing.bezierCurve: [0.42, 0, 0.58, 1, 1, 1] }
            NumberAnimation { target: root; property: "opacity"; from: 0; to: 1; duration: 300; easing.type: Easing.BezierSpline; easing.bezierCurve: [0.42, 0, 0.58, 1, 1, 1] }
        }
    }
    exit: Transition {
        ParallelAnimation {
            NumberAnimation { target: root; property: "x"; from: root.dockX; to: root.dockX + 8; duration: 300; easing.type: Easing.BezierSpline; easing.bezierCurve: [0.42, 0, 0.58, 1, 1, 1] }
            NumberAnimation { target: root; property: "opacity"; from: 1; to: 0; duration: 300; easing.type: Easing.BezierSpline; easing.bezierCurve: [0.42, 0, 0.58, 1, 1, 1] }
        }
    }

    Theme { id: designTheme; dark: root.dark; variant: root.themeVariant }

    ListModel {
        id: callItems
        ListElement { peer: "Gustavo Andrade Lemos"; timestamp: "02/12"; direction: "outgoing"; status: "Efetuada"; duration: "2 min"; meeting: false }
        ListElement { peer: "Gustavo Andrade Lemos"; timestamp: "02/12"; direction: "outgoing"; status: "Efetuada"; duration: "2 s"; meeting: false }
        ListElement { peer: "Gustavo Andrade Lemos"; timestamp: "02/12"; direction: "incoming"; status: "Recebida"; duration: "41 s"; meeting: false }
        ListElement { peer: "Gustavo Andrade Lemos"; timestamp: "02/12"; direction: "incoming"; status: "Recebida"; duration: "3 min"; meeting: false }
        ListElement { peer: "Gustavo Andrade Lemos"; timestamp: "01/12"; direction: "incoming"; status: "Recebida"; duration: "5 min"; meeting: true }
        ListElement { peer: "Gustavo Andrade Lemos"; timestamp: "30/11"; direction: "outgoing"; status: "Efetuada"; duration: "2 min"; meeting: false }
        ListElement { peer: "Gustavo Andrade Lemos"; timestamp: "24/11"; direction: "outgoing"; status: "Efetuada"; duration: "6 min"; meeting: true }
        ListElement { peer: "Gustavo Andrade Lemos"; timestamp: "24/11"; direction: "incoming"; status: "Perdidas"; duration: ""; meeting: false }
    }
    ListModel {
        id: agendaItems
        ListElement { hour: "10:00"; duration: "10:15"; title: "Daily - Finance & DX Platform"; detail: "Reuniões do Microsoft Teams"; status: "Encerrada"; hasJoin: false }
        ListElement { hour: "12:30"; duration: "13:45"; title: "Almoço"; detail: "Link de reunião indisponível neste evento."; status: ""; hasJoin: false }
        ListElement { hour: "14:00"; duration: "14:15"; title: "\"Daily\" banking"; detail: "Reuniões do Microsoft Teams"; status: ""; hasJoin: true }
    }

    background: Rectangle {
        color: root.panelColor
        border.color: root.lineColor
        border.width: 1
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        RowLayout {
            Layout.fillWidth: true
            Layout.preferredHeight: 56
            Layout.minimumHeight: 56
            Layout.leftMargin: 12
            Layout.rightMargin: 9
            spacing: 8

            Rectangle {
                Layout.preferredWidth: 32
                Layout.preferredHeight: 32
                radius: 9
                color: designTheme.brandWash
                FluentIcon { anchors.centerIn: parent; name: "CallRegular"; tone: "brand"; iconSize: 16 }
            }
            Text {
                Layout.fillWidth: true
                text: root.tr("calls.calls", "Chamadas")
                color: root.textColor
                font.pixelSize: 14
                font.weight: Font.DemiBold
                elide: Text.ElideRight
            }
            ToolButton {
                id: callsRefreshButton
                implicitWidth: 32; implicitHeight: 32; padding: 0
                display: AbstractButton.IconOnly
                background: Rectangle { radius: 8; color: callsRefreshButton.hovered ? designTheme.surface3 : "transparent" }
                contentItem: FluentIcon { name: "ArrowClockwiseRegular"; tone: root.dark ? "muted" : "light"; iconSize: 15 }
                HoverHandler { cursorShape: Qt.PointingHandCursor }
                ToolTip.text: root.tr("calls.refreshCalls", "Atualizar chamadas"); ToolTip.visible: hovered
                onClicked: callsRefreshNotice.restart()
            }
            ToolButton {
                id: callsCloseButton
                implicitWidth: 32; implicitHeight: 32; padding: 0
                display: AbstractButton.IconOnly
                background: Rectangle { radius: 8; color: callsCloseButton.hovered ? designTheme.surface3 : "transparent" }
                contentItem: FluentIcon { name: "DismissRegular"; tone: root.dark ? "muted" : "light"; iconSize: 17 }
                HoverHandler { cursorShape: Qt.PointingHandCursor }
                ToolTip.text: root.tr("calls.closePane", "Fechar painel"); ToolTip.visible: hovered
                onClicked: root.close()
            }
        }

        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.lineColor }

        RowLayout {
            Layout.fillWidth: true
            Layout.preferredHeight: 48
            Layout.minimumHeight: 48
            spacing: 0

            Repeater {
                model: [
                    { key: "calls", label: root.tr("calls.calls", "Chamadas") },
                    { key: "agenda", label: root.tr("calls.todayAgenda", "Agenda do dia") }
                ]
                delegate: Item {
                    required property var modelData
                    Layout.fillWidth: true
                    Layout.preferredHeight: 48
                    Layout.minimumHeight: 48
                    readonly property bool selected: root.activeTab === modelData.key
                    Row {
                        anchors.centerIn: parent
                        spacing: 8
                        FluentIcon { name: modelData.key === "calls" ? "CallRegular" : "CalendarMonthRegular"; tone: selected ? "brand" : (root.dark ? "muted" : "light"); iconSize: 15 }
                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            text: modelData.label + (modelData.key === "calls" ? "  (195)" : "")
                            color: selected ? root.brandColor : root.mutedColor
                            font.pixelSize: 12
                            font.weight: Font.DemiBold
                        }
                    }
                    Rectangle {
                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.bottom: parent.bottom
                        width: Math.min(parent.width - 32, 134)
                        height: 2
                        color: selected ? designTheme.brand : "transparent"
                    }
                    MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.activeTab = modelData.key }
                }
            }
        }

        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.lineColor }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true

            ColumnLayout {
                anchors.fill: parent
                visible: root.activeTab === "calls"
                spacing: 0

                Flickable {
                    id: callsFlick
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds
                    contentWidth: width
                    contentHeight: callsContent.implicitHeight + 24
                    ColumnLayout {
                        id: callsContent
                        x: 12; y: 12
                        width: callsFlick.width - 24
                        spacing: 12

                        Rectangle {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 144
                            radius: 12
                            color: root.surfaceColor
                            border.color: root.lineColor
                            Rectangle {
                                x: 14; y: 14; width: 40; height: 40; radius: 12; color: designTheme.brandWash
                                FluentIcon { anchors.centerIn: parent; name: "VideoRegular"; tone: "brand"; iconSize: 19 }
                            }
                            Column {
                                x: 66; y: 15; width: parent.width - 80; spacing: 3
                                Text { text: root.tr("calls.meetings", "Reuniões"); color: root.textColor; font.pixelSize: 14; font.weight: Font.DemiBold }
                                Text { width: parent.width; text: root.tr("meeting.calendarOnly", "Para iniciar uma reunião, abra o calendário e escolha Reunir agora."); color: root.mutedColor; font.pixelSize: 11; lineHeight: 17; wrapMode: Text.WordWrap }
                            }
                            Button {
                                id: openCalendarButton
                                anchors { left: parent.left; right: parent.right; bottom: parent.bottom; leftMargin: 14; rightMargin: 14; bottomMargin: 14 }
                                height: 40
                                padding: 0
                                background: Rectangle { radius: 8; color: openCalendarButton.hovered ? designTheme.brandHover : designTheme.brand; border.color: openCalendarButton.hovered ? designTheme.brandHover : designTheme.brand }
                                contentItem: Row {
                                    anchors.centerIn: parent
                                        width: implicitWidth
                                    spacing: 8
                                    FluentIcon { name: "CalendarMonthRegular"; tone: "light"; iconSize: 16 }
                                    Text { anchors.verticalCenter: parent.verticalCenter; text: root.tr("meeting.openCalendar", "Abrir calendário"); color: designTheme.textOnAccent; font.pixelSize: 14; font.weight: Font.DemiBold }
                                    FluentIcon { name: "ChevronRightRegular"; tone: "light"; iconSize: 15 }
                                }
                                onClicked: root.openCalendarRequested()
                            }
                        }

                        Rectangle {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 60
                            radius: 12
                            color: root.surfaceColor
                            border.color: root.lineColor
                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 12; anchors.rightMargin: 12
                                spacing: 10
                                Rectangle {
                                    Layout.preferredWidth: 32; Layout.preferredHeight: 32
                                    radius: 9; color: designTheme.brandWash
                                    FluentIcon { anchors.centerIn: parent; name: "ClockRegular"; tone: "brand"; iconSize: 16 }
                                }
                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 2
                                    Text { text: root.tr("calls.callTime", "Tempo em chamadas"); color: root.textColor; font.pixelSize: 12; font.weight: Font.DemiBold }
                                    Text { text: root.tr("calls.recentRecords", "195 registros recentes").replace("{n}", "195"); color: root.mutedColor; font.pixelSize: 10 }
                                }
                                Rectangle {
                                    radius: 6
                                    color: root.panelColor
                                    border.color: root.lineColor
                                    implicitWidth: durationText.implicitWidth + 16
                                    implicitHeight: 30
                                    Text { id: durationText; anchors.centerIn: parent; text: "27 h 31 min"; color: root.brandColor; font.pixelSize: 12; font.weight: Font.Medium }
                                }
                            }
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            Layout.leftMargin: 2; Layout.rightMargin: 2
                            Text { text: root.tr("calls.recentCalls", "Chamadas recentes"); color: root.textColor; font.pixelSize: 12; font.weight: Font.DemiBold; Layout.fillWidth: true }
                            Text { text: "Teams"; color: root.mutedColor; font.pixelSize: 10 }
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 6
                            Repeater {
                                model: [
                                    { key: "all", label: root.tr("calls.all", "Todas"), count: "195" },
                                    { key: "meetings", label: root.tr("calls.meetings", "Reuniões"), count: "28" },
                                    { key: "missed", label: root.tr("calls.missed", "Perdidas"), count: "24" }
                                ]
                                delegate: Rectangle {
                                    required property var modelData
                                    readonly property bool selected: root.activeFilter === modelData.key
                                    Layout.preferredHeight: 28
                                    Layout.preferredWidth: filterLabel.implicitWidth + 20
                                    radius: 14
                                    color: selected ? designTheme.brandWash : root.panelColor
                                    border.color: selected ? designTheme.brand : root.lineColor
                                    Text { id: filterLabel; anchors.centerIn: parent; text: modelData.label + " " + modelData.count; color: parent.selected ? root.brandColor : root.mutedColor; font.pixelSize: 10 }
                                    MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.activeFilter = modelData.key }
                                }
                            }
                        }

                        Repeater {
                            model: callItems
                            delegate: Rectangle {
                                required property string peer
                                required property string timestamp
                                required property string direction
                                required property string status
                                required property string duration
                                required property bool meeting
                                readonly property bool missed: status === "Perdidas"
                                readonly property bool filteredOut: root.activeFilter === "meetings" && !meeting || root.activeFilter === "missed" && !missed
                                Layout.fillWidth: true
                                Layout.preferredHeight: filteredOut ? 0 : 58
                                visible: !filteredOut
                                radius: 12
                                color: root.surfaceColor
                                border.color: root.lineColor
                                RowLayout {
                                    anchors.fill: parent
                                    anchors.margins: 9
                                    spacing: 10
                                    Rectangle {
                                        Layout.preferredWidth: 36; Layout.preferredHeight: 36
                                        radius: 9
                                        color: missed ? designTheme.dangerSubtle : designTheme.brandWash
                                        FluentIcon { anchors.centerIn: parent; name: missed ? "CallMissedRegular" : direction === "incoming" ? "CallInboundRegular" : "CallOutboundRegular"; tone: missed ? "danger" : "brand"; iconSize: 16 }
                                    }
                                    ColumnLayout {
                                        Layout.fillWidth: true
                                        spacing: 3
                                        RowLayout {
                                            Layout.fillWidth: true
                                            Text { text: peer; color: root.textColor; font.pixelSize: 12; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                                            Text { text: timestamp; color: root.mutedColor; font.pixelSize: 10 }
                                        }
                                        Text { text: status + (duration.length ? " · " + duration : ""); color: root.mutedColor; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                                    }
                                }
                            }
                        }

                        Button {
                            id: scheduleCallButton
                            Layout.fillWidth: true
                            Layout.preferredHeight: 40
                            padding: 0
                            background: Rectangle { radius: 8; color: scheduleCallButton.hovered ? designTheme.surface3 : root.surfaceColor; border.color: root.lineColor }
                            contentItem: Row {
                                anchors.centerIn: parent
                                spacing: 8
                                FluentIcon { name: "CalendarMonthRegular"; tone: "brand"; iconSize: 15 }
                                Text { anchors.verticalCenter: parent.verticalCenter; text: root.tr("calls.scheduleNext", "Programar próxima chamada"); color: root.textColor; font.pixelSize: 12; font.weight: Font.DemiBold }
                            }
                            onClicked: root.openCalendarRequested()
                        }
                    }
                    ScrollBar.vertical: ScrollBar {
                        id: callsScrollBar
                        policy: ScrollBar.AsNeeded
                        width: 5
                        contentItem: Rectangle { radius: 3; color: designTheme.surface3; opacity: callsScrollBar.active ? 0.9 : 0.55 }
                        background: Rectangle { color: "transparent" }
                    }
                }
            }

            ColumnLayout {
                anchors.fill: parent
                visible: root.activeTab === "agenda"
                spacing: 0

                Rectangle {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 78
                    Layout.leftMargin: 12; Layout.rightMargin: 12
                    Layout.topMargin: 12
                    radius: 12
                    color: root.surfaceColor
                    border.color: root.lineColor
                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 14; anchors.rightMargin: 8
                        spacing: 12
                        Rectangle {
                            Layout.preferredWidth: 40; Layout.preferredHeight: 40
                            radius: 12; color: designTheme.brandWash
                            FluentIcon { anchors.centerIn: parent; name: "CalendarMonthRegular"; tone: "brand"; iconSize: 20 }
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 3
                            Text { text: root.tr("calls.today", "Agenda de hoje"); color: root.textColor; font.pixelSize: 14; font.weight: Font.DemiBold }
                            Text { text: root.todayLabel; color: root.mutedColor; font.pixelSize: 11; elide: Text.ElideRight; Layout.fillWidth: true }
                        }
                        ToolButton {
                            id: agendaRefreshButton
                            implicitWidth: 32; implicitHeight: 32; padding: 0
                            display: AbstractButton.IconOnly
                            background: Rectangle { radius: 8; color: agendaRefreshButton.hovered ? designTheme.surface3 : "transparent" }
                            contentItem: FluentIcon { name: "ArrowClockwiseRegular"; tone: root.dark ? "muted" : "light"; iconSize: 14 }
                            ToolTip.text: root.tr("calls.refreshCalls", "Atualizar agenda"); ToolTip.visible: hovered
                            onClicked: agendaRefreshNotice.restart()
                        }
                    }
                }

                Flickable {
                    id: agendaFlick
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.topMargin: 12
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds
                    contentWidth: width
                    contentHeight: agendaContent.implicitHeight
                    ColumnLayout {
                        id: agendaContent
                        x: 12
                        width: agendaFlick.width - 24
                        spacing: 8
                        Repeater {
                            model: agendaItems
                            delegate: Rectangle {
                                required property string hour
                                required property string duration
                                required property string title
                                required property string detail
                                required property string status
                                required property bool hasJoin
                                Layout.fillWidth: true
                                Layout.preferredHeight: hasJoin ? 128 : 84
                                radius: 12
                                color: root.surfaceColor
                                border.color: root.lineColor
                                Rectangle {
                                    x: 12; y: 12; width: 32; height: 32; radius: 9; color: designTheme.brandWash
                                    FluentIcon { anchors.centerIn: parent; name: "VideoRegular"; tone: "brand"; iconSize: 15 }
                                }
                                Text {
                                    x: 54; y: 12; width: parent.width - 66; height: 20
                                    text: title; color: root.textColor; font.pixelSize: 12; font.weight: Font.DemiBold; elide: Text.ElideRight
                                }
                                Row {
                                    x: 54; y: 36; height: 16; spacing: 5
                                    FluentIcon { anchors.verticalCenter: parent.verticalCenter; name: "ClockRegular"; tone: "muted"; iconSize: 12 }
                                    Text { anchors.verticalCenter: parent.verticalCenter; text: hour + " – " + duration + (status.length ? " · " + status : ""); color: root.mutedColor; font.pixelSize: 10 }
                                }
                                Text {
                                    anchors { left: parent.left; leftMargin: 54; right: parent.right; rightMargin: 12; top: parent.top; topMargin: 58 }
                                    text: detail; color: root.mutedColor; font.pixelSize: 10; elide: Text.ElideRight
                                }
                                Button {
                                    id: joinMeetingButton
                                    visible: hasJoin
                                    anchors { left: parent.left; right: parent.right; bottom: parent.bottom; leftMargin: 12; rightMargin: 12; bottomMargin: 12 }
                                    height: 32; padding: 0
                                    background: Rectangle { radius: 8; color: joinMeetingButton.hovered ? designTheme.brandHover : designTheme.brand; border.color: designTheme.brand }
                                    contentItem: Row {
                                        anchors.centerIn: parent
                                        width: implicitWidth
                                        spacing: 7
                                        FluentIcon { name: "VideoRegular"; tone: "light"; iconSize: 13 }
                                        Text { anchors.verticalCenter: parent.verticalCenter; text: root.tr("calls.joinMeeting", "Entrar na reunião"); color: designTheme.textOnAccent; font.pixelSize: 11; font.weight: Font.DemiBold }
                                    }
                                    onClicked: root.joinMeetingRequested(title)
                                }
                            }
                        }
                        Text {
                            Layout.fillWidth: true
                            Layout.topMargin: 2
                            text: root.tr("calls.openEventHint", "Abra uma reunião pelo botão de entrada no cartão do evento.")
                            color: root.mutedColor
                            font.pixelSize: 10
                            lineHeight: 15
                            wrapMode: Text.WordWrap
                            visible: agendaItems.count > 0
                        }
                    }
                    ScrollBar.vertical: ScrollBar {
                        id: agendaScrollBar
                        policy: ScrollBar.AsNeeded
                        width: 5
                        contentItem: Rectangle { radius: 3; color: designTheme.surface3; opacity: agendaScrollBar.active ? 0.9 : 0.55 }
                        background: Rectangle { color: "transparent" }
                    }
                }

                Button {
                    id: fullCalendarButton
                    Layout.fillWidth: true
                    Layout.preferredHeight: 40
                    Layout.leftMargin: 12; Layout.rightMargin: 12; Layout.bottomMargin: 12
                    padding: 0
                    background: Rectangle { radius: 8; color: fullCalendarButton.hovered ? designTheme.surface3 : root.surfaceColor; border.color: root.lineColor }
                    contentItem: Row {
                        anchors.centerIn: parent
                        width: implicitWidth
                        spacing: 8
                        FluentIcon { name: "CalendarMonthRegular"; tone: "brand"; iconSize: 15 }
                        Text { anchors.verticalCenter: parent.verticalCenter; text: root.tr("calls.fullCalendar", "Abrir calendário completo"); color: root.textColor; font.pixelSize: 12; font.weight: Font.DemiBold }
                        FluentIcon { name: "ChevronRightRegular"; tone: root.dark ? "muted" : "light"; iconSize: 14 }
                    }
                    onClicked: root.openCalendarRequested()
                }
            }
        }
    }

    Timer { id: callsRefreshNotice; interval: 700; onTriggered: {} }
    Timer { id: agendaRefreshNotice; interval: 700; onTriggered: {} }
}
