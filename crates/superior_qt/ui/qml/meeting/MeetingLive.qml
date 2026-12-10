import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtMultimedia
import "../"
import SuperiorTeams.Native 1.0

Window {
    id: root
    opacity: 0
    width: 1180; height: 780; minimumWidth: 860; minimumHeight: 620
    title: root.meetingTitle
    property bool dark: true
    property string themeVariant: "dark"
    property var catalog: ({})
    color: designTheme.dark ? "#1f1f1f" : designTheme.appBg
    palette.window: color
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
    property bool screenShareActive: false
    property bool reactionsVisible: false
    property bool focusView: false
    property int elapsedSeconds: 0
    property string meetingTitle: "Reunião de equipe"
    property string activePanel: ""
    property string callState: "idle"
    property string callIssue: ""
    property string rosterJson: "{\"participants\":{}}"
    property string networkJson: "{}"
    property var participants: []
    Theme { id: designTheme; dark: root.dark; variant: root.themeVariant }
    property color ink: designTheme.appText
    property color muted: designTheme.muted
    property color line: designTheme.dark ? "#414141" : designTheme.line
    property color panel: designTheme.dark ? "#292929" : designTheme.surface1
    property color raised: designTheme.surface2
    property color brand: designTheme.brand
    property color brandLight: designTheme.brandBright
    signal leftMeeting()
    signal microphoneToggleRequested(bool enabled)

    function applyRoster() {
        let snapshot = {}
        try { snapshot = JSON.parse(root.rosterJson || "{}") } catch (error) { snapshot = {} }
        const entries = snapshot.participants || (snapshot.roster && snapshot.roster.participants) || {}
        const colors = ["#6d68cf", "#1786a6", "#238d72", "#9b5b9a", "#a66d3f", "#5273aa"]
        const next = []
        for (const [mri, participant] of Object.entries(entries)) {
            if (!participant || (participant.state && participant.state !== "active")) continue
            const details = participant.details || participant.user || participant
            const name = details.displayName || details.name || participant.displayName || participant.name || "Participante"
            const initials = name.split(/\s+/).filter(Boolean).slice(0, 2).map((part) => part[0]).join("").toUpperCase() || "?"
            next.push({ id: mri, name, initials, color: colors[next.length % colors.length], muted: participant.muted === true || participant.isMuted === true, inLobby: participant.inLobby === true })
        }
        root.participants = next
    }

    onRosterJsonChanged: applyRoster()
    onScreenShareActiveChanged: if (!screenShareActive) receivedScreenOutput.clearOutput()
    Component.onCompleted: applyRoster()
    onClosing: function(close) { root.leftMeeting() }

    function elapsedLabel() { return String(Math.floor(elapsedSeconds / 60)).padStart(2, "0") + ":" + String(elapsedSeconds % 60).padStart(2, "0") }
    function tr(key, fallback, values) {
        let result = catalog && catalog[key] ? catalog[key] : fallback
        if (values) for (const name in values) result = result.split("{" + name + "}").join(String(values[name]))
        return result
    }
    function openPanel(name) { activePanel = activePanel === name ? "" : name; if (activePanel === "people") showPeople = true; if (activePanel === "chat") showChat = true }

    onVisibleChanged: if (visible) { elapsedSeconds = 0; opacity = 0; liveEnter.restart() }
    NumberAnimation { id: liveEnter; target: root; property: "opacity"; from: 0; to: 1; duration: 180; easing.type: Easing.OutCubic }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 64
            color: root.panel
            border.color: root.line
            border.width: 0
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 12
                anchors.rightMargin: 8
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 170
                    spacing: 10
                    FluentIcon { name: "ShieldCheckmarkRegular"; tone: "muted"; iconSize: 18 }
                    FluentIcon { name: "TimerRegular"; tone: "muted"; iconSize: 15 }
                    Text { text: root.elapsedLabel(); color: root.muted; font.pixelSize: 12; font.weight: Font.Medium }
                    Text { text: root.tr("meeting.participantCount", "{count} participantes", { count: root.participants.length }); color: root.muted; font.pixelSize: 12; Layout.leftMargin: 8; elide: Text.ElideRight }
                }

                RowLayout {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.fillWidth: true
                    spacing: 0
                    MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: root.microphoneOn ? "MicRegular" : "MicOffRegular"; label: root.tr("meeting.toolbarMicrophone", "Microfone"); tone: root.microphoneOn ? "dark" : "brand"; enabled: root.callState === "connected"; onClicked: root.microphoneToggleRequested(!root.microphoneOn) }
                    ToolButton { implicitWidth: 20; implicitHeight: 54; padding: 0; text: "⌄"; enabled: false; palette.buttonText: root.muted; ToolTip.text: "Selecione dispositivos antes de ingressar"; ToolTip.visible: hovered }
                    MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: root.cameraOn ? "CameraRegular" : "CameraOffRegular"; label: root.tr("meeting.toolbarCamera", "Câmera"); tone: root.cameraOn ? "dark" : "brand"; enabled: false; ToolTip.text: "A câmera ainda não está conectada à mídia da chamada"; ToolTip.visible: hovered }
                    ToolButton { implicitWidth: 20; implicitHeight: 54; padding: 0; text: "⌄"; enabled: false; palette.buttonText: root.muted; ToolTip.text: "A câmera ainda não está conectada à chamada"; ToolTip.visible: hovered }
                    MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: "ShareAndroidRegular"; label: root.tr("meeting.share", "Compartilhar"); tone: "dark"; enabled: false; ToolTip.text: "Compartilhamento de tela ainda não está disponível"; ToolTip.visible: hovered }
                    Rectangle { Layout.preferredWidth: 1; Layout.preferredHeight: 38; Layout.leftMargin: 7; Layout.rightMargin: 7; color: "#555555" }
                    MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: "EmojiRegular"; label: root.tr("meeting.react", "Reagir"); enabled: false }
                    MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: "PeopleRegular"; label: root.tr("meeting.people", "Pessoas"); onClicked: root.openPanel("people") }
                    MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: "ChatRegular"; label: root.tr("meeting.chat", "Chat"); onClicked: root.openPanel("chat") }
                    MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: "OptionsRegular"; label: root.tr("meeting.controlsTitle", "Controles"); onClicked: moreMenu.open() }
                    MeetingControl { dark: root.dark; themeVariant: root.themeVariant; iconName: "MoreHorizontalRegular"; label: root.tr("meeting.more", "Mais"); onClicked: moreMenu.open() }
                }

                RowLayout {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 92
                    Layout.alignment: Qt.AlignRight | Qt.AlignVCenter
                    spacing: 0
                    Rectangle { Layout.preferredWidth: 1; Layout.preferredHeight: 38; color: "#555555" }
                    Button {
                        Layout.preferredWidth: 66; Layout.preferredHeight: 56
                        text: root.tr("meeting.leaveShort", "Sair")
                        onClicked: root.close()
                        background: Rectangle { radius: 6; color: parent.hovered ? Qt.rgba(0.8, 0.08, 0.12, 0.1) : "transparent" }
                        contentItem: ColumnLayout {
                            spacing: 2
                            FluentIcon { Layout.alignment: Qt.AlignHCenter; name: "CallEndRegular"; tone: "danger"; iconSize: 20 }
                            Text { Layout.alignment: Qt.AlignHCenter; text: parent.parent.text; color: designTheme.danger; font.pixelSize: 10; elide: Text.ElideRight }
                        }
                    }
                    ToolButton { implicitWidth: 24; implicitHeight: 54; text: "⌄"; palette.buttonText: root.muted; onClicked: moreMenu.open() }
                }
            }
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Rectangle { anchors.fill: parent; color: designTheme.dark ? "#1f1f1f" : designTheme.appBg }

            GridLayout {
                anchors.centerIn: parent
                width: Math.min(parent.width - 32, 1280)
                height: Math.min(parent.height - 32, 680)
                columns: root.focusView ? 1 : (width >= 900 ? 2 : 1)
                rowSpacing: 12
                columnSpacing: 12

                Repeater {
                    model: root.focusView ? root.participants.slice(0, 1) : root.participants
                    delegate: Rectangle {
                        required property int index
                        required property var modelData
                        property var person: modelData
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        Layout.minimumHeight: 210
                        color: root.raised
                        radius: 8
                        border.color: root.line
                        clip: true

                        Rectangle {
                            anchors.fill: parent
                            gradient: Gradient {
                                GradientStop { position: 0; color: Qt.darker(person.color, 1.75) }
                                GradientStop { position: 1; color: Qt.darker(person.color, 2.8) }
                            }
                        }
                        Rectangle {
                            anchors.centerIn: parent
                            width: Math.min(parent.width, parent.height) * 0.27
                            height: width
                            radius: width / 2
                            color: person.color
                            border.color: Qt.rgba(1, 1, 1, 0.18)
                            border.width: 1
                            Text { anchors.centerIn: parent; text: person.initials; color: "white"; font.pixelSize: Math.max(24, parent.width * 0.3); font.weight: Font.DemiBold }
                        }
                        RowLayout {
                            anchors.left: parent.left; anchors.bottom: parent.bottom; anchors.margins: 10
                            spacing: 7
                            Rectangle {
                                radius: 4
                                color: Qt.rgba(0, 0, 0, 0.65)
                                implicitWidth: participantLabel.implicitWidth + 24
                                implicitHeight: 30
                                RowLayout {
                                    anchors.fill: parent; anchors.leftMargin: 8; anchors.rightMargin: 8; spacing: 6
                                    FluentIcon { name: person.muted ? "MicOffRegular" : "MicRegular"; tone: "light"; iconSize: 13 }
                                    Text { id: participantLabel; text: person.name; color: root.ink; font.pixelSize: 12; elide: Text.ElideRight; Layout.maximumWidth: 250 }
                                }
                            }
                        }
                        FluentIcon { visible: root.handRaised && index === 0; anchors.right: parent.right; anchors.top: parent.top; anchors.margins: 14; name: "HandRightRegular"; tone: "brand"; iconSize: 24 }
                    }
                }
            }

            Text {
                visible: root.participants.length === 0
                anchors.centerIn: parent
                text: root.callIssue || (root.callState === "connected" ? "Aguardando participantes" : "Conectando à reunião…")
                color: root.callIssue ? designTheme.danger : root.muted
                font.pixelSize: 15
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                width: Math.min(parent.width * 0.65, 520)
            }

            VideoOutput {
                id: receivedScreenOutput
                visible: root.screenShareActive
                anchors.centerIn: parent
                width: Math.min(parent.width - 48, 1100)
                height: Math.min(parent.height - 48, 760)
                z: 5
                fillMode: VideoOutput.PreserveAspectFit
                endOfStreamPolicy: VideoOutput.KeepLastFrame
                MeetingScreenVideoOutput { target: receivedScreenOutput.videoSink }
            }

            Rectangle {
                visible: ["people", "chat", "audio", "camera"].includes(root.activePanel)
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.bottom: parent.bottom
                anchors.margins: 12
                width: Math.min(340, parent.width - 24)
                radius: 9
                color: root.panel
                border.color: root.line
                z: 10
                ColumnLayout { anchors.fill: parent; anchors.margins: 14; spacing: 10
                    RowLayout { Layout.fillWidth: true
                        Text { Layout.fillWidth: true; text: root.activePanel === "people" ? root.tr("meeting.participantCount", "{count} participantes", { count: root.participants.length }) : root.activePanel === "chat" ? root.tr("meeting.chat", "Chat da reunião") : root.activePanel === "audio" ? root.tr("meeting.audioInput", "Dispositivos de áudio") : root.tr("meeting.cameraSettings", "Configurações da câmera"); color: root.ink; font.pixelSize: 14; font.weight: Font.DemiBold }
                        ToolButton { text: "×"; onClicked: { root.activePanel = ""; root.showPeople = false; root.showChat = false } }
                    }
                    Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.line }
                    Repeater { visible: root.activePanel === "people"; model: root.participants
                        delegate: RowLayout { required property var modelData; Layout.fillWidth: true; spacing: 10
                            Rectangle { Layout.preferredWidth: 36; Layout.preferredHeight: 36; radius: 18; color: modelData.color; Text { anchors.centerIn: parent; text: modelData.initials; color: "white"; font.pixelSize: 10; font.weight: Font.DemiBold } }
                            Text { Layout.fillWidth: true; text: modelData.name + (modelData.inLobby ? " · aguardando no lobby" : ""); color: root.ink; font.pixelSize: 12; elide: Text.ElideRight }
                            FluentIcon { visible: modelData.muted; name: "MicOffRegular"; tone: "muted"; iconSize: 15 }
                        }
                    }
                    ColumnLayout { visible: root.activePanel === "audio"; Layout.fillWidth: true; spacing: 10
                        Text { text: root.tr("meeting.audioOutput", "Saída de áudio"); color: root.ink; font.pixelSize: 12; font.weight: Font.DemiBold }
                        ComboBox { Layout.fillWidth: true; model: [root.tr("meeting.systemDefault", "Padrão do sistema"), "Alto-falantes (Realtek)", "Headphones"]; currentIndex: 0 }
                        Text { text: root.tr("meeting.audioInput", "Microfone"); color: root.ink; font.pixelSize: 12; font.weight: Font.DemiBold; Layout.topMargin: 8 }
                        ComboBox { Layout.fillWidth: true; model: [root.tr("meeting.systemDefault", "Padrão do sistema"), "Microphone Array", "Headset microphone"]; currentIndex: 0 }
                        RowLayout { Layout.fillWidth: true; spacing: 8
                            FluentIcon { name: "MicRegular"; tone: "muted"; iconSize: 15 }
                            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 7; radius: 4; color: root.raised
                                Rectangle { width: parent.width * 0.46; height: parent.height; radius: 4; color: root.brandLight }
                            }
                        }
                        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; Layout.topMargin: 4; color: root.line }
                        RowLayout { Layout.fillWidth: true
                            Text { Layout.fillWidth: true; text: root.tr("meeting.noiseSuppression", "Supressão de ruído"); color: root.ink; font.pixelSize: 12 }
                            ComboBox { model: [root.tr("meeting.noiseAuto", "Automático"), root.tr("meeting.noiseLow", "Baixa"), root.tr("meeting.noiseOff", "Desativada")]; currentIndex: 0 }
                        }
                        CheckBox { text: root.tr("meeting.musicMode", "Modo de música"); palette.text: root.ink; font.pixelSize: 12 }
                        Item { Layout.fillHeight: true }
                    }
                    ColumnLayout { visible: root.activePanel === "camera"; Layout.fillWidth: true; spacing: 10
                        Text { text: root.tr("meeting.selectCamera", "Selecionar câmera"); color: root.ink; font.pixelSize: 12; font.weight: Font.DemiBold }
                        ComboBox { Layout.fillWidth: true; model: [root.tr("meeting.systemDefault", "Padrão do sistema"), "Integrated Camera", "USB Camera"]; currentIndex: 0 }
                        Text { text: root.tr("meeting.backgrounds", "Plano de fundo"); color: root.ink; font.pixelSize: 12; font.weight: Font.DemiBold; Layout.topMargin: 8 }
                        RowLayout { Layout.fillWidth: true; spacing: 6
                            Repeater { model: [root.tr("meeting.noBackground", "Nenhum"), root.tr("meeting.blurBackground", "Desfoque"), root.tr("meeting.backgroundPickerTitle", "Efeitos")]
                                delegate: Button { required property string modelData; required property int index; Layout.fillWidth: true; text: modelData; onClicked: { if (index === 1) effectsPanel.selectedBackground = "blur"; else if (index === 0) effectsPanel.selectedBackground = "none"; effectsPanel.open() } }
                            }
                        }
                        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; Layout.topMargin: 4; color: root.line }
                        Text { text: root.tr("meeting.cameraAdjustmentsTitle", "Ajustes da câmera"); color: root.ink; font.pixelSize: 12; font.weight: Font.DemiBold }
                        CheckBox { text: root.tr("meeting.autoFraming", "Enquadramento automático"); palette.text: root.ink; font.pixelSize: 12 }
                        CheckBox { text: root.tr("meeting.adjustBrightness", "Ajustar brilho"); palette.text: root.ink; font.pixelSize: 12 }
                        CheckBox { text: root.tr("meeting.softFocus", "Foco suave"); palette.text: root.ink; font.pixelSize: 12 }
                        Item { Layout.fillHeight: true }
                    }
                    Text { visible: root.activePanel === "chat"; Layout.fillWidth: true; Layout.fillHeight: true; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; text: "O chat desta reunião ainda não está conectado."; color: root.muted; font.pixelSize: 12; wrapMode: Text.Wrap }
                    Item { visible: root.activePanel === "people"; Layout.fillHeight: true }
                }
            }
        }
    }

    Popup {
        id: reactionsPopup
        x: Math.max(8, (root.width - width) / 2)
        y: root.height - height - 78
        padding: 8
        background: Rectangle { color: root.panel; radius: 8; border.color: root.line }
        RowLayout { spacing: 4
            Repeater { model: ["👍", "❤️", "😂", "😮", "👏"]
                delegate: ToolButton { required property string modelData; text: modelData; font.pixelSize: 22; onClicked: { reactionBanner.reaction = modelData; reactionBanner.visible = true; reactionsPopup.close(); reactionTimer.restart() } }
            }
        }
    }

    Popup {
        id: moreMenu
        x: root.width - width - 14
        y: 62
        width: 280
        padding: 8
        background: Rectangle { color: root.panel; radius: 8; border.color: root.line }
        ColumnLayout { width: parent.width; spacing: 2
            Text { Layout.fillWidth: true; Layout.margins: 8; text: root.tr("meeting.more", "Mais opções"); color: root.ink; font.pixelSize: 12; font.weight: Font.DemiBold }
            Button { Layout.fillWidth: true; text: root.focusView ? root.tr("meeting.galleryView", "Exibição de galeria") : root.tr("meeting.focusView", "Exibição de foco"); onClicked: { root.focusView = !root.focusView; moreMenu.close() } }
            Button { Layout.fillWidth: true; text: root.recording ? root.tr("meeting.stopRecording", "Parar gravação") : root.tr("meeting.startRecording", "Iniciar gravação"); enabled: false }
            Button { Layout.fillWidth: true; text: root.tr("meeting.raiseHand", "Levantar a mão"); enabled: false }
            Button { Layout.fillWidth: true; text: root.tr("meeting.leaveMeeting", "Sair da reunião"); onClicked: { root.close(); moreMenu.close() } }
        }
    }

    MeetingEffectsPanel {
        id: effectsPanel
        theme: designTheme
        catalog: root.catalog
        selectedBackground: "none"
    }

    Rectangle { id: reactionBanner; property string reaction: ""; visible: false; anchors.centerIn: parent; width: 80; height: 80; radius: 40; color: root.panel; border.color: root.line; z: 20
        Text { anchors.centerIn: parent; text: reactionBanner.reaction; font.pixelSize: 48 }
    }
    Timer { id: reactionTimer; interval: 1900; onTriggered: reactionBanner.visible = false }
    Timer { interval: 1000; repeat: true; running: root.visible && root.callState === "connected"; onTriggered: root.elapsedSeconds += 1 }
}
