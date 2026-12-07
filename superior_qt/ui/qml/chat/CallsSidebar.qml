import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"
import "../"

Popup {
    id: root
    x: parent ? parent.width - width : 0
    y: 45
    width: Math.min(350, parent ? parent.width - 16 : 350)
    height: parent ? parent.height - 45 : 720
    padding: 0
    modal: false
    focus: false
    closePolicy: Popup.CloseOnEscape
    property bool dark: true
    property string themeVariant: "dark"
    property var catalog: ({})
    Theme { id: designTheme; dark: root.dark; variant: root.themeVariant }
    property color panelColor: designTheme.chatList
    property color surfaceColor: designTheme.surface2
    property color textColor: designTheme.appText
    property color mutedColor: designTheme.muted
    property color lineColor: designTheme.line
    property color brandColor: designTheme.brandBright
    property string activeTab: "calls"
    property string activeFilter: "all"
    signal openCalendarRequested()
    signal openChatRequested(string chatTitle)
    signal joinMeetingRequested(string meetingTitle)

    function tr(key, fallback) { return catalog && catalog[key] ? catalog[key] : fallback }

    background: Rectangle { color: root.panelColor; border.color: root.lineColor; border.width: 1 }

    ListModel {
        id: callItems
        ListElement { peer: "Rafael Ozelin"; timestamp: "14:32"; direction: "outgoing"; outcome: "Concluída"; duration: "12 min"; meeting: false; group: false }
        ListElement { peer: "Devs Sem Líderes"; timestamp: "13:08"; direction: "incoming"; outcome: "Concluída"; duration: "38 min"; meeting: true; group: true }
        ListElement { peer: "Vitor Hugo Arthuzo"; timestamp: "11:45"; direction: "incoming"; outcome: "Perdida"; duration: ""; meeting: false; group: false }
        ListElement { peer: "Camila Silva Nunes"; timestamp: "Ontem"; direction: "outgoing"; outcome: "Concluída"; duration: "6 min"; meeting: false; group: false }
        ListElement { peer: "Planning — Sprint 42"; timestamp: "Ontem"; direction: "incoming"; outcome: "Concluída"; duration: "52 min"; meeting: true; group: true }
        ListElement { peer: "Natan de Souza Costa"; timestamp: "07/11"; direction: "incoming"; outcome: "Recusada"; duration: ""; meeting: false; group: false }
    }
    ListModel {
        id: agendaItems
        ListElement { hour: "09:00"; title: "Planning — Sprint 42"; people: "Time de Engenharia · 8 participantes" }
        ListElement { hour: "10:00"; title: "Daily — Sync Devs Sem Líderes"; people: "Canal Geral · 6 participantes" }
        ListElement { hour: "14:00"; title: "Alinhamento de arquitetura"; people: "Robert, Rafael e Camila" }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true; Layout.preferredHeight: 55
            Layout.leftMargin: 14; Layout.rightMargin: 9; spacing: 8
            Rectangle { width: 31; height: 31; radius: 8; color: designTheme.brandWash
                FluentIcon { anchors.centerIn: parent; name: "CallRegular"; tone: "brand"; iconSize: 16 }
            }
            Text { text: root.tr("calls.calls", "Chamadas"); color: root.textColor; font.pixelSize: 13; font.weight: Font.DemiBold; Layout.fillWidth: true }
            ToolButton { text: "⟳"; palette.buttonText: root.mutedColor; ToolTip.text: root.tr("calls.refreshCalls", "Atualizar histórico"); ToolTip.visible: hovered; onClicked: localNotice.restart() }
            ToolButton { text: "×"; palette.buttonText: root.mutedColor; ToolTip.text: root.tr("calls.closePane", "Fechar painel"); ToolTip.visible: hovered; onClicked: root.close() }
        }
        Rectangle { Layout.fillWidth: true; height: 1; color: root.lineColor }
        RowLayout { Layout.fillWidth: true; Layout.preferredHeight: 43; spacing: 0
            Repeater { model: [{key:"calls",label:root.tr("calls.calls", "Chamadas")},{key:"agenda",label:root.tr("calls.todayAgenda", "Agenda do dia")}]
                delegate: Item { required property var modelData; Layout.fillWidth: true; Layout.fillHeight: true
                    Text { anchors.centerIn: parent; text: modelData.label; color: root.activeTab === modelData.key ? root.brandColor : root.mutedColor; font.pixelSize: 10; font.weight: Font.DemiBold }
                    Rectangle { anchors.bottom: parent.bottom; anchors.horizontalCenter: parent.horizontalCenter; width: Math.min(parent.width - 22, 120); height: 2; color: root.brandColor; visible: root.activeTab === modelData.key }
                    MouseArea { anchors.fill: parent; onClicked: root.activeTab = modelData.key }
                }
            }
        }
        Rectangle { Layout.fillWidth: true; height: 1; color: root.lineColor }
        ColumnLayout { visible: root.activeTab === "calls"; Layout.fillWidth: true; Layout.fillHeight: true; Layout.margins: 12; spacing: 10
            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 119; radius: 10; color: root.surfaceColor; border.color: root.lineColor
                ColumnLayout { anchors.fill: parent; anchors.margins: 12; spacing: 7
                    RowLayout { Layout.fillWidth: true; spacing: 9
                        FluentIcon { name: "VideoRegular"; tone: "brand"; iconSize: 20 }
                        ColumnLayout { Layout.fillWidth: true; spacing: 2
                            Text { text: root.tr("calls.meeting", "Reunião"); color: root.textColor; font.pixelSize: 11; font.weight: Font.DemiBold }
                            Text { text: root.tr("meeting.calendarOnly", "Inicie ou agende uma reunião"); color: root.mutedColor; font.pixelSize: 9 }
                        }
                    }
                    Button { Layout.fillWidth: true; Layout.preferredHeight: 34; text: root.tr("calls.fullCalendar", "Abrir calendário") + "  ›"; highlighted: true; font.pixelSize: 10; onClicked: root.openCalendarRequested() }
                }
            }
            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 72; radius: 9; color: root.surfaceColor; border.color: root.lineColor
                RowLayout { anchors.fill: parent; anchors.margins: 10; spacing: 5
                    ColumnLayout { Layout.fillWidth: true; spacing: 3
                        Text { text: root.tr("calls.callTime", "Tempo em chamadas"); color: root.mutedColor; font.pixelSize: 9 }
                        Text { text: "1 h 48 min"; color: root.textColor; font.pixelSize: 15; font.weight: Font.DemiBold }
                    }
                    Rectangle { width: 1; height: 34; color: root.lineColor }
                    ColumnLayout { Layout.fillWidth: true; spacing: 3
                        Text { text: root.tr("calls.recentCalls", "Chamadas recentes"); color: root.mutedColor; font.pixelSize: 9 }
                        Text { text: String(callItems.count); color: root.textColor; font.pixelSize: 15; font.weight: Font.DemiBold }
                    }
                }
            }
            RowLayout { Layout.fillWidth: true; spacing: 5
                Repeater { model: [{key:"all",label:root.tr("calls.all", "Todas")},{key:"meetings",label:root.tr("calls.meetings", "Reuniões")},{key:"missed",label:root.tr("calls.missed", "Perdidas")}]
                    delegate: Button { required property var modelData; text: modelData.label; highlighted: root.activeFilter === modelData.key; font.pixelSize: 9; onClicked: root.activeFilter = modelData.key }
                }
            }
            ListView { Layout.fillWidth: true; Layout.fillHeight: true; clip: true; spacing: 7; model: callItems
                delegate: Rectangle { required property int index; required property string peer; required property string timestamp; required property string direction; required property string outcome; required property string duration; required property bool meeting; required property bool group
                    property bool missed: direction === "incoming" && outcome === "Perdida"
                    visible: (root.activeFilter === "all" || root.activeFilter === "meetings" && meeting || root.activeFilter === "missed" && missed); height: visible ? 68 : 0; width: ListView.view.width; radius: 9; color: root.surfaceColor; border.color: root.lineColor
                    RowLayout { anchors.fill: parent; anchors.margins: 9; spacing: 8
                        Rectangle { width: 31; height: 31; radius: group ? 8 : 16; color: missed ? designTheme.dangerSubtle : designTheme.brandWash
                            FluentIcon { anchors.centerIn: parent; name: missed ? "CallMissedRegular" : direction === "incoming" ? "CallInboundRegular" : "CallOutboundRegular"; tone: missed ? "danger" : "brand"; iconSize: 16 }
                        }
                        ColumnLayout { Layout.fillWidth: true; spacing: 3
                            RowLayout { Layout.fillWidth: true
                                Text { text: peer; color: root.textColor; font.pixelSize: 10; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                                Text { text: timestamp; color: root.mutedColor; font.pixelSize: 8 }
                            }
                            Text { text: (direction === "incoming" ? root.tr("calls.received", "Recebida") : root.tr("calls.placed", "Realizada")) + " · " + (duration.length ? duration : outcome) + (meeting ? " · " + root.tr("calls.meeting", "Reunião") : ""); color: root.mutedColor; font.pixelSize: 8; elide: Text.ElideRight; Layout.fillWidth: true }
                            Button { visible: !meeting; text: root.tr("calls.openConversation", "Abrir conversa") + "  ›"; flat: true; font.pixelSize: 8; leftPadding: 0; topPadding: 0; bottomPadding: 0; onClicked: root.openChatRequested(peer) }
                        }
                    }
                }
            }
            Text { id: notice; visible: text.length > 0; text: root.tr("calls.localHistoryUpdated", "Histórico local de demonstração atualizado."); color: root.mutedColor; font.pixelSize: 8 }
        }
        ColumnLayout { visible: root.activeTab === "agenda"; Layout.fillWidth: true; Layout.fillHeight: true; Layout.margins: 13; spacing: 9
            Text { text: root.tr("calls.agendaLabel", "Agenda do dia"); color: root.mutedColor; font.pixelSize: 9; font.weight: Font.DemiBold }
            ListView { Layout.fillWidth: true; Layout.fillHeight: true; clip: true; spacing: 7; model: agendaItems
                delegate: Rectangle { required property string hour; required property string title; required property string people; width: ListView.view.width; height: 84; radius: 9; color: root.surfaceColor; border.color: root.lineColor
                    ColumnLayout { anchors.fill: parent; anchors.margins: 10; spacing: 5
                        RowLayout { Layout.fillWidth: true
                            Text { text: hour; color: root.brandColor; font.pixelSize: 9; font.weight: Font.DemiBold }
                            Item { Layout.fillWidth: true }
                            FluentIcon { name: "CalendarMonthRegular"; tone: "muted"; iconSize: 14 }
                        }
                        Text { text: title; color: root.textColor; font.pixelSize: 10; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                        Text { text: people; color: root.mutedColor; font.pixelSize: 8; elide: Text.ElideRight; Layout.fillWidth: true }
                        Button { text: root.tr("calls.joinMeeting", "Participar"); flat: true; font.pixelSize: 8; leftPadding: 0; topPadding: 0; bottomPadding: 0; onClicked: root.joinMeetingRequested(title) }
                    }
                }
            }
            Button { Layout.fillWidth: true; text: root.tr("calls.fullCalendar", "Abrir calendário completo"); onClicked: root.openCalendarRequested() }
        }
    }
    Timer { id: localNotice; interval: 1300; onTriggered: notice.text = ""; onRunningChanged: if (running) notice.text = "Atualizado agora · dados locais" }
}
