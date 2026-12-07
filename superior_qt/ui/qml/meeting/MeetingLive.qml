import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Window {
    id: root
    opacity: 0
    width: 1180; height: 780; minimumWidth: 860; minimumHeight: 620
    title: "Reunião — Superior Teams"
    property bool dark: true
    property string themeVariant: "dark"
    property var catalog: ({})
    color: designTheme.appBg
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
    property bool microphoneOn: true
    property bool cameraOn: false
    property bool handRaised: false
    property bool recording: false
    property bool showChat: false
    property bool showPeople: false
    property bool shareScreen: false
    property bool reactionsVisible: false
    property int elapsedSeconds: 0
    property string meetingTitle: "Reunião de equipe"
    Theme { id: designTheme; dark: root.dark; variant: root.themeVariant }
    property color ink: designTheme.appText
    property color muted: designTheme.muted
    property color line: designTheme.line
    property color panel: designTheme.surface1
    property color raised: designTheme.surface2
    property color brand: designTheme.brand
    property color brandLight: designTheme.brandBright
    signal leftMeeting()
    function elapsedLabel() { return String(Math.floor(elapsedSeconds / 60)).padStart(2, "0") + ":" + String(elapsedSeconds % 60).padStart(2, "0") }
    function tr(key, fallback, values) { let result = catalog && catalog[key] ? catalog[key] : fallback; if (values) for (const name in values) result = result.split("{" + name + "}").join(String(values[name])); return result }

    onVisibleChanged: if (visible) { opacity = 0; liveEnter.restart() }
    NumberAnimation { id: liveEnter; target: root; property: "opacity"; from: 0; to: 1; duration: 180; easing.type: Easing.OutCubic }

    ColumnLayout { anchors.fill: parent; spacing: 0
        RowLayout { Layout.fillWidth: true; Layout.preferredHeight: 58; Layout.leftMargin: 18; Layout.rightMargin: 18
            ColumnLayout { Layout.fillWidth: true; spacing: 3
                Text { text: root.meetingTitle; color: root.ink; font.pixelSize: 14; font.bold: true }
                Text { text: root.elapsedLabel() + "  ·  " + root.tr("meeting.callConnected", "Você está na reunião"); color: root.muted; font.pixelSize: 10 }
            }
            ToolButton { icon.source: "../assets/fluent/PeopleRegular-" + (designTheme.highContrast ? "brand" : root.dark ? "dark" : "light") + ".svg"; icon.width: 19; icon.height: 19; onClicked: { root.showPeople = !root.showPeople; if (root.showPeople) root.showChat = false } ToolTip.text: root.tr("meeting.people", "Pessoas"); ToolTip.visible: hovered }
            ToolButton { icon.source: "../assets/fluent/ChatRegular-" + (designTheme.highContrast ? "brand" : root.dark ? "dark" : "light") + ".svg"; icon.width: 19; icon.height: 19; onClicked: { root.showChat = !root.showChat; if (root.showChat) root.showPeople = false } ToolTip.text: root.tr("meeting.chat", "Chat da reunião"); ToolTip.visible: hovered }
            ToolButton { icon.source: "../assets/fluent/MoreHorizontalRegular-" + (designTheme.highContrast ? "brand" : root.dark ? "dark" : "light") + ".svg"; icon.width: 19; icon.height: 19; onClicked: moreMenu.open(); ToolTip.text: root.tr("meeting.more", "Mais"); ToolTip.visible: hovered }
        }
        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.line }
        RowLayout { Layout.fillWidth: true; Layout.fillHeight: true; spacing: 0
            Item { Layout.fillWidth: true; Layout.fillHeight: true
                GridLayout { anchors.centerIn: parent; width: Math.min(parent.width - 36, 1060); height: Math.min(parent.height - 40, 620); columns: 2; rowSpacing: 10; columnSpacing: 10
                    Repeater { model: [ { initials: "NB", name: "Neverson Bento", color: "#008f6b" }, { initials: "RF", name: "Robert Frederico", color: "#168bd2" }, { initials: "RO", name: "Rafael Ozelin", color: "#00a887" }, { initials: "CS", name: "Camila Silva Nunes", color: "#7858ba" } ]
                        delegate: Rectangle { required property var modelData; required property int index; property int participantIndex: index; Layout.fillWidth: true; Layout.fillHeight: true; color: root.raised; radius: 8; border.color: root.line; clip: true
                            Rectangle { anchors.fill: parent; gradient: Gradient {
                                GradientStop { position: 0; color: Qt.darker(modelData.color, 1.7) }
                                GradientStop { position: 1; color: Qt.darker(modelData.color, 2.8) }
                            } }
                            Rectangle { anchors.centerIn: parent; width: Math.min(parent.width, parent.height) * .29; height: width; radius: width / 2; color: modelData.color; Text { anchors.centerIn: parent; text: modelData.initials; color: "white"; font.pixelSize: 30; font.bold: true } }
                            Rectangle { anchors.left: parent.left; anchors.bottom: parent.bottom; anchors.margins: 10; radius: 4; color: designTheme.meetingParticipantLabelBackground; width: participantName.implicitWidth + 22; height: 29
                                RowLayout { anchors.centerIn: parent; spacing: 6
                                    FluentIcon { name: participantIndex === 1 ? "MicOffRegular" : "MicRegular"; tone: designTheme.highContrast ? "brand" : root.dark ? "dark" : "light"; iconSize: 13 }
                                    Text { id: participantName; text: modelData.name; color: root.ink; font.pixelSize: 10 }
                                }
                            }
                        }
                    }
                }
                Rectangle { visible: root.shareScreen; anchors.centerIn: parent; width: Math.min(parent.width - 48, 820); height: Math.min(parent.height - 48, 510); z: 5; radius: 8; color: designTheme.surface1; border.color: root.brand
                    ColumnLayout { anchors.centerIn: parent; spacing: 12
                        FluentIcon { Layout.alignment: Qt.AlignHCenter; name: "ShareScreenStartRegular"; tone: "brand"; iconSize: 32 }
                        Text { Layout.alignment: Qt.AlignHCenter; text: root.tr("meeting.yourSharedScreen", "Você está compartilhando sua tela"); color: root.ink; font.pixelSize: 15; font.weight: Font.DemiBold }
                    }
                }
            }
            Rectangle { visible: root.showChat || root.showPeople; Layout.preferredWidth: visible ? 320 : 0; Layout.fillHeight: true; color: root.panel
                ColumnLayout { anchors.fill: parent; anchors.margins: 15; spacing: 10
                    RowLayout { Layout.fillWidth: true
                        Text { text: root.showPeople ? root.tr("meeting.participantCount", "{count} participantes", { count: 4 }) : root.tr("meeting.chat", "Chat da reunião"); color: root.ink; font.pixelSize: 14; font.bold: true; Layout.fillWidth: true }
                        ToolButton { text: "×"; onClicked: { root.showPeople = false; root.showChat = false } }
                    }
                    Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.line }
                    Repeater { visible: root.showPeople; model: ["Neverson Bento", "Robert Frederico", "Rafael Ozelin", "Camila Silva Nunes"]
                        delegate: Text { required property int index; required property string modelData; Layout.fillWidth: true; text: "●  " + modelData + (index === 0 ? " · " + root.tr("meeting.organizer", "Organizador") : ""); color: root.ink; font.pixelSize: 11; padding: 8 }
                    }
                    ListView { visible: root.showChat; Layout.fillWidth: true; Layout.fillHeight: true; model: meetingMessages; clip: true
                        delegate: Column { width: parent.width; spacing: 3
                            Text { text: author; color: root.brandLight; font.pixelSize: 10 }
                            Text { text: body; color: root.ink; font.pixelSize: 11; wrapMode: Text.Wrap; width: parent.width }
                            Item { height: 8 }
                        }
                    }
                    Item { visible: root.showPeople; Layout.fillHeight: true }
                    Text { visible: root.showChat && meetingMessages.count === 0; Layout.fillWidth: true; Layout.fillHeight: true; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; text: root.tr("meeting.chatEmpty", "Ainda não há mensagens."); color: root.muted; font.pixelSize: 10 }
                    RowLayout { visible: root.showChat; Layout.fillWidth: true
                        TextField { id: meetingDraft; Layout.fillWidth: true; placeholderText: root.tr("meeting.writeMessage", "Digite uma mensagem"); onAccepted: sendMeetingMessage() }
                        ToolButton { text: "➤"; ToolTip.text: root.tr("meeting.sendMessage", "Enviar"); ToolTip.visible: hovered; onClicked: sendMeetingMessage() }
                    }
                }
            }
        }
        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 82; color: designTheme.chromePanel
            RowLayout { anchors.centerIn: parent; spacing: 8
                MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: root.microphoneOn ? "MicRegular" : "MicOffRegular"; label: root.microphoneOn ? root.tr("meeting.microphoneOff", "Desativar microfone") : root.tr("meeting.microphoneOn", "Ativar microfone"); tone: root.microphoneOn ? "dark" : "brand"; onClicked: root.microphoneOn = !root.microphoneOn }
                MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: root.cameraOn ? "CameraRegular" : "CameraOffRegular"; label: root.cameraOn ? root.tr("meeting.cameraOff", "Desativar câmera") : root.tr("meeting.cameraOn", "Ativar câmera"); tone: root.cameraOn ? "dark" : "brand"; onClicked: root.cameraOn = !root.cameraOn }
                MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: "ShareScreenStartRegular"; label: root.shareScreen ? root.tr("meeting.stopSharing", "Parar compartilhamento") : root.tr("meeting.share", "Compartilhar"); onClicked: root.shareScreen ? root.shareScreen = false : shareSourceDialog.open() }
                MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: "HandRightRegular"; label: root.handRaised ? root.tr("meeting.lowerHand", "Abaixar a mão") : root.tr("meeting.raiseHand", "Levantar a mão"); tone: root.handRaised ? "brand" : "dark"; onClicked: root.handRaised = !root.handRaised }
                MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: "EmojiAddRegular"; label: root.tr("meeting.react", "Reagir"); onClicked: reactionsPopup.open() }
                MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: root.recording ? "RecordStopRegular" : "RecordRegular"; label: root.recording ? root.tr("meeting.stopRecording", "Parar gravação") : root.tr("meeting.startRecording", "Iniciar gravação"); tone: root.recording ? "brand" : "dark"; onClicked: root.recording = !root.recording }
                Button { text: root.tr("meeting.leaveShort", "Sair"); highlighted: true; onClicked: { root.leftMeeting(); root.close() } }
            }
        }
    }
    ListModel { id: meetingMessages
        ListElement { author: "Robert Frederico"; body: "Bom dia! Vamos começar." }
        ListElement { author: "Rafael Ozelin"; body: "Estou vendo a apresentação." }
    }
    Popup { id: reactionsPopup; x: (root.width - width) / 2; y: root.height - 150; padding: 8; background: Rectangle { color: root.panel; radius: 8; border.color: root.line }
        Row { spacing: 6; Repeater { model: ["👍", "❤️", "😂", "😮", "👏", "🎉"]
            delegate: ToolButton { required property int index; required property string modelData; text: modelData; font.pixelSize: 22; ToolTip.text: [root.tr("meeting.reactionLike", "Curtir"), root.tr("meeting.reactionHeart", "Amei"), root.tr("meeting.reactionLaugh", "Rir"), root.tr("meeting.reactionSurprised", "Surpresa"), root.tr("meeting.reactionApplause", "Aplausos"), root.tr("meeting.reactionApplause", "Aplausos")][index]; ToolTip.visible: hovered; onClicked: { reactionBanner.reaction = modelData; reactionBanner.visible = true; reactionsPopup.close(); reactionTimer.restart() } }
        } }
    }
    Popup { id: moreMenu; x: root.width - width - 18; y: 56; width: 220; padding: 6; background: Rectangle { color: root.panel; radius: 8; border.color: root.line }
        Column { width: parent.width
            MenuItem { text: root.tr("meeting.audioInput", "Microfone") }
            MenuItem { text: root.tr("meeting.chat", "Chat da reunião"); onTriggered: { root.showChat = true; root.showPeople = false } }
            MenuItem { text: root.recording ? root.tr("meeting.stopRecording", "Parar gravação") : root.tr("meeting.startRecording", "Iniciar gravação"); onTriggered: root.recording = !root.recording }
        }
    }
    Dialog { id: shareSourceDialog; title: root.tr("meeting.chooseShareSource", "Escolha o que compartilhar"); modal: true; standardButtons: Dialog.Cancel; anchors.centerIn: parent
        ColumnLayout { width: 320; spacing: 7
            Button { Layout.fillWidth: true; text: root.tr("meeting.wholeScreen", "Tela inteira"); onClicked: { root.shareScreen = true; shareSourceDialog.close() } }
            Button { Layout.fillWidth: true; text: root.tr("meeting.applicationWindow", "Janela"); onClicked: { root.shareScreen = true; shareSourceDialog.close() } }
        }
    }
    Rectangle { id: reactionBanner; property string reaction: ""; visible: false; anchors.horizontalCenter: parent.horizontalCenter; anchors.verticalCenter: parent.verticalCenter; width: 80; height: 80; radius: 40; color: root.panel; border.color: root.line
        Text { anchors.centerIn: parent; text: reactionBanner.reaction; font.pixelSize: 48 }
    }
    Timer { id: reactionTimer; interval: 1900; onTriggered: reactionBanner.visible = false }
    Timer { interval: 1000; repeat: true; running: root.visible; onTriggered: root.elapsedSeconds += 1 }
    function sendMeetingMessage() { if (meetingDraft.text.trim()) { meetingMessages.append({ author: "Neverson Bento", body: meetingDraft.text }); meetingDraft.clear() } }
}
